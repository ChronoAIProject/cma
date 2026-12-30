//! Read-only view of a pool's outstanding claim custody.

use std::{collections::HashMap, time::Duration};

use futures_util::TryStreamExt as _;
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
use mongodb::bson::{self, doc, Document};
use serde::Serialize;

use super::{integer, status, string, AttemptError, OutboxDebtStore, WriterError};

const SAMPLE_LIMIT: i64 = 8;
const QUERY_BUDGET: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PoolClaimDiagnostic {
    pub(crate) guard_id: String,
    pub(crate) origin_operation_kind: &'static str,
    pub(crate) cleanup_outcome: &'static str,
    pub(crate) cleanup_error: Option<&'static str>,
}

impl OutboxDebtStore {
    /// Sample lease rows by the pool index, then look up their exact guard IDs.
    // formal: open — A bounded Mongo read and projected diagnostic. Claim custody is unchanged.
    pub(crate) async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<PoolClaimDiagnostic>, WriterError> {
        let kind = CompensationDebtKind::PoolClaimCleanup;
        let mut leases = self
            .pool_claim_leases
            .find(doc! {"pool_id": pool_id})
            .sort(doc! {"_id": 1})
            .projection(doc! {"_id": 1, "sandbox_id": 1, "op_id": 1, "op_fence": 1})
            .limit(SAMPLE_LIMIT)
            .max_time(QUERY_BUDGET)
            .await?;
        let mut keys = Vec::new();
        while let Some(lease) = leases.try_next().await? {
            let fence = u64::try_from(integer(&lease, "op_fence")?)
                .map_err(|_| WriterError::Invalid("pool claim fence"))?;
            let key_tree = DeterministicKeyTree::new(
                string(&lease, "sandbox_id")?,
                string(&lease, "op_id")?,
                fence,
            );
            keys.push((
                key_tree.compensation_debt_key(kind),
                string(&lease, "_id")?.to_owned(),
            ));
        }
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let guard_ids: Vec<_> = keys.iter().map(|(guard_id, _)| guard_id.as_str()).collect();
        let mut guards = self
            .rows
            .find(doc! {
                "_id": {"$in": guard_ids},
                "kind": kind.as_str(),
                "payload.pool_id": pool_id,
            })
            .projection(doc! {
                "_id": 1, "payload.claim_key": 1, "payload.is_prepared_refill": 1,
                "status": 1, "last_error": 1,
            })
            .limit(SAMPLE_LIMIT)
            .max_time(QUERY_BUDGET)
            .await?;
        let mut guard_rows = HashMap::new();
        while let Some(guard) = guards.try_next().await? {
            guard_rows.insert(string(&guard, "_id")?.to_owned(), guard);
        }
        Ok(keys
            .into_iter()
            .map(|(guard_id, claim_key)| {
                let guard = guard_rows.get(&guard_id);
                describe(guard_id, &claim_key, guard)
            })
            .collect())
    }
}

// formal: open — Check a BSON projection and emit only fixed labels and the derived guard ID.
fn describe(guard_id: String, claim_key: &str, guard: Option<&Document>) -> PoolClaimDiagnostic {
    let mut diagnostic = PoolClaimDiagnostic {
        guard_id,
        origin_operation_kind: "unknown",
        cleanup_outcome: "guard_missing",
        cleanup_error: None,
    };
    let Some(guard) = guard else {
        return diagnostic;
    };
    diagnostic.cleanup_outcome = "guard_mismatch";
    let Ok(payload) = guard.get_document("payload") else {
        return diagnostic;
    };
    if payload.get_str("claim_key").ok() != Some(claim_key) {
        return diagnostic;
    }
    // Txn-1 writes this discriminator. The ordinary path requires a fenced
    // provisioning Sandbox and the refill path uses a private refill origin.
    diagnostic.origin_operation_kind = match payload.get_bool("is_prepared_refill") {
        Ok(true) => "prepared_refill",
        Ok(false) => "provision_sandbox",
        Err(_) => "unknown",
    };
    diagnostic.cleanup_outcome = status(guard).map_or("unknown", |state| state.as_str());
    diagnostic.cleanup_error = guard
        .get("last_error")
        .cloned()
        .and_then(|value| bson::deserialize_from_bson::<AttemptError>(value).ok())
        .map(AttemptError::as_str);
    diagnostic
}
