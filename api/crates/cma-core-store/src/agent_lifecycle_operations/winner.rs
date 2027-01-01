//! A request that loses the insert for its scope answers with the operation
//! that won it, never with a second operation.
use super::{rules::*, OperationError, ReadFields};
use layer2_core::{operation_keys::DeterministicKeyTree, StoreError};
use mongodb::{
    bson::{doc, Document, Timestamp},
    ClientSession, Collection,
};
use serde::de::DeserializeOwned;
use std::time::Duration;

pub const CREATE_ROUTE: &str = "create_agent_lifecycle";

/// Bounds each wait for the winner: for its open transaction to end, and for
/// its insert to become majority-visible.
pub const WINNER_READ_LIMIT: Duration = Duration::from_secs(5);

/// The scope of one create request and the digest of what it asks for.
pub struct IngressRequest<'a, D> {
    pub owner: &'a str,
    pub key: &'a str,
    /// Compute the digest. It is only needed when the scope holds an operation.
    pub digest: D,
}

/// The stored operations of one application.
pub struct StoredOperations<'a, R: Send + Sync> {
    pub operations: &'a Collection<R>,
    pub fields: ReadFields<R>,
    /// Compute the digest of a stored request. It is only needed when none was saved.
    pub request_digest: fn(&R) -> Result<String, StoreError>,
}

// formal: blocked — Match the operation of this scope, or an older one that was stored with its key only. | BSON document and SHA-256 | The scope is the digest of owner, route and key. | lifecycle_winner::a_scope_is_found_by_its_digest_or_its_old_key
fn scope_filter(owner: &str, key: &str) -> Document {
    let scope = DeterministicKeyTree::ingress_scope_key(owner, CREATE_ROUTE, key);
    doc! {
        "owner": owner,
        "$or": [
            { "ingress_scope": scope },
            { "ingress_scope": { "$exists": false }, "key": key },
        ],
    }
}

/// Read the operation that holds the scope of this request.
// formal: core — Answer with the stored operation only when it was created for the same request. | MongoDB driver, SHA-256 and Serde | A read in a session waits within the bound. Check the version first, then compute only the digests that are needed. Also decided by agent_lifecycle_operations::rules::operation_version. | agent_lifecycle_operations::rules::same_request
pub async fn lookup_ingress<R: DeserializeOwned + Send + Sync + Unpin>(
    stored: &StoredOperations<'_, R>,
    request: IngressRequest<'_, impl FnOnce() -> Result<String, StoreError>>,
    session: Option<&mut ClientSession>,
) -> Result<Option<R>, OperationError> {
    let scope = scope_filter(request.owner, request.key);
    let find = stored.operations.find_one(scope);
    let record = match session {
        Some(session) => find.max_time(WINNER_READ_LIMIT).session(session).await,
        None => find.await,
    }?;
    let Some(record) = record else {
        return Ok(None);
    };
    let fields = (stored.fields)(&record);
    require_version(fields.schema_version)?;
    let saved = match fields.saved_digest {
        Some(digest) => digest.to_owned(),
        None => (stored.request_digest)(&record)?,
    };
    if !same_request(&saved, &(request.digest)()?) {
        return Err(OperationError::Refused(StoreError::RevisionConflict {
            expected: 0,
            actual: 1,
        }));
    }
    Ok(Some(record))
}

// formal: core — Refuse an operation of another schema version. | Rust String | Name the found version in the text. | agent_lifecycle_operations::rules::operation_version
fn require_version(version: i64) -> Result<(), StoreError> {
    if operation_version(version) {
        Ok(())
    } else {
        Err(StoreError::Malformed(format!(
            "unsupported document schema version {version}"
        )))
    }
}

/// Reads the operation that won this scope. `met_at` is the session time of
/// the transaction that met it; the majority read waits, within a bound,
/// for that time, so the loser returns the winner while its commit is still
/// replicating. A read that does not wait may not see that commit yet.
// formal: core — Answer with the winner, or refuse while it is not visible. | MongoDB driver | Advance a new session to the time of the caller before the read. | agent_lifecycle_operations::rules::visible_winner
pub async fn read_winner<R: DeserializeOwned + Send + Sync + Unpin>(
    stored: &StoredOperations<'_, R>,
    request: IngressRequest<'_, impl FnOnce() -> Result<String, StoreError>>,
    met_at: Option<Timestamp>,
) -> Result<R, OperationError> {
    let mut session = stored.operations.client().start_session().await?;
    if let Some(met_at) = met_at {
        session.advance_operation_time(met_at);
    }
    let found = lookup_ingress(stored, request, Some(&mut session)).await?;
    visible_winner(found).map_err(|NotVisible| {
        OperationError::Refused(StoreError::Unavailable(
            "lifecycle operation is not majority visible".into(),
        ))
    })
}
