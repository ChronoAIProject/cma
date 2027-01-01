//! Read-only view of a pool's outstanding claim custody.

use std::{collections::HashMap, time::Duration};

use bson::{doc, Document};
use cma_types::{CompensationDebtKind, DeterministicKeyTree};
use serde::Serialize;

use crate::{
    outbox_pool_claim_diagnostic_rules::{
        diagnostic_fence, diagnostic_guard_query, diagnostic_guard_route, diagnostic_origin_label,
        diagnostic_status_label, DiagnosticGuardRoute,
    },
    outbox_rules::AttemptError,
    outbox_stored_fields::{integer, status, string, StoredFieldError},
};

const SAMPLE_LIMIT: i64 = 8;
const QUERY_BUDGET: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PoolClaimDiagnostic {
    pub guard_id: String,
    pub origin_operation_kind: &'static str,
    pub cleanup_outcome: &'static str,
    pub cleanup_error: Option<&'static str>,
}

pub struct PoolClaimDiagnosticQuery {
    pub filter: Document,
    pub projection: Document,
    pub limit: i64,
    pub max_time: Duration,
}

#[async_trait::async_trait]
pub trait PoolClaimDiagnosticPort: Sync {
    type Error: Send;
    type Cursor: Send;

    fn stored_field_error(&self, error: StoredFieldError) -> Self::Error;
    async fn leases(&self, query: PoolClaimDiagnosticQuery) -> Result<Self::Cursor, Self::Error>;
    async fn guards(&self, query: PoolClaimDiagnosticQuery) -> Result<Self::Cursor, Self::Error>;
    async fn next(&self, cursor: &mut Self::Cursor) -> Result<Option<Document>, Self::Error>;
}

// formal: blocked — Read the original indexed Mongo candidates and retain their order using diagnostic_fence, diagnostic_guard_query and describe. | outbox_pool_claim_diagnostic::diagnostic_reads_exact_pool_and_skips_empty_guard_query
pub async fn pending_claim_diagnostics<P: PoolClaimDiagnosticPort>(
    port: &P,
    pool_id: &str,
) -> Result<Vec<PoolClaimDiagnostic>, P::Error> {
    let kind = CompensationDebtKind::PoolClaimCleanup;
    let mut leases = port
        .leases(PoolClaimDiagnosticQuery {
            filter: doc! {"pool_id": pool_id},
            projection: doc! {"_id": 1, "sandbox_id": 1, "op_id": 1, "op_fence": 1},
            limit: SAMPLE_LIMIT,
            max_time: QUERY_BUDGET,
        })
        .await?;
    let mut keys = Vec::new();
    while let Some(lease) = port.next(&mut leases).await? {
        let stored_fence =
            integer(&lease, "op_fence").map_err(|error| port.stored_field_error(error))?;
        let fence = diagnostic_fence(stored_fence).ok_or_else(|| {
            port.stored_field_error(StoredFieldError::Invalid("pool claim fence"))
        })?;
        let sandbox =
            string(&lease, "sandbox_id").map_err(|error| port.stored_field_error(error))?;
        let operation = string(&lease, "op_id").map_err(|error| port.stored_field_error(error))?;
        let key_tree = DeterministicKeyTree::new(sandbox, operation, fence);
        keys.push((
            key_tree.compensation_debt_key(kind),
            string(&lease, "_id")
                .map_err(|error| port.stored_field_error(error))?
                .to_owned(),
        ));
    }
    if !diagnostic_guard_query(keys.len()) {
        return Ok(Vec::new());
    }
    let guard_ids: Vec<_> = keys.iter().map(|(guard_id, _)| guard_id.as_str()).collect();
    let mut guards = port
        .guards(PoolClaimDiagnosticQuery {
            filter: doc! {
                "_id": {"$in": guard_ids}, "kind": kind.as_str(), "payload.pool_id": pool_id,
            },
            projection: doc! {
                "_id": 1, "payload.claim_key": 1, "payload.is_prepared_refill": 1,
                "status": 1, "last_error": 1,
            },
            limit: SAMPLE_LIMIT,
            max_time: QUERY_BUDGET,
        })
        .await?;
    let mut guard_rows = HashMap::new();
    while let Some(guard) = port.next(&mut guards).await? {
        let id = string(&guard, "_id").map_err(|error| port.stored_field_error(error))?;
        guard_rows.insert(id.to_owned(), guard);
    }
    Ok(keys
        .into_iter()
        .map(|(guard_id, claim_key)| {
            let guard = guard_rows.get(&guard_id);
            describe(guard_id, &claim_key, guard)
        })
        .collect())
}

// formal: blocked — Decode only the selected original BSON payload using diagnostic_guard_route, then use the proved origin and status labels. | outbox_pool_claim_diagnostic::diagnostic_reads_exact_pool_and_skips_empty_guard_query
fn describe(guard_id: String, claim_key: &str, guard: Option<&Document>) -> PoolClaimDiagnostic {
    let observed = guard.map(|guard| {
        let payload = guard.get_document("payload").ok()?;
        let claim = payload.get_str("claim_key").ok()?;
        Some((claim, (guard, payload)))
    });
    match diagnostic_guard_route(claim_key, observed) {
        DiagnosticGuardRoute::Refused(cleanup_outcome) => PoolClaimDiagnostic {
            guard_id,
            origin_operation_kind: "unknown",
            cleanup_outcome,
            cleanup_error: None,
        },
        DiagnosticGuardRoute::Describe((guard, payload)) => PoolClaimDiagnostic {
            guard_id,
            origin_operation_kind: diagnostic_origin_label(
                payload.get_bool("is_prepared_refill").ok(),
            ),
            cleanup_outcome: diagnostic_status_label(status(guard).ok()),
            cleanup_error: guard
                .get("last_error")
                .cloned()
                .and_then(|value| bson::deserialize_from_bson::<AttemptError>(value).ok())
                .map(AttemptError::as_str),
        },
    }
}
