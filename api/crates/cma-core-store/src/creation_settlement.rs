//! Same-session lifecycle settlement of linked creation evidence.

use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

pub mod rules;
use crate::creation_expiry::rules::expired_creation_settled;
use rules::{
    lifecycle_predecessor_claim, lifecycle_settlement_route, SettlementRoute,
    StoredLifecycleExpiry, StoredLifecycleToken,
};

// formal: core — Follow the claimed or predecessor route and write on the same session. | creation_settlement::rules::lifecycle_settlement_route
pub async fn settle_lifecycle<E: From<mongodb::error::Error>>(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    filter: &Document,
    update: &Document,
    transition_claimed_outcome: impl AsyncFnOnce(
        &Collection<Document>,
        &mut ClientSession,
        &str,
        &str,
        Document,
        Document,
    ) -> Result<bool, E>,
    claim_identity: fn(&str) -> Option<(&str, i64)>,
    invalid_status: fn(&str) -> E,
) -> Result<bool, E> {
    let [status_field, lease_field, token_field, expiry_field] =
        match lifecycle_settlement_route(filter.get_str("lease_token").ok()) {
            SettlementRoute::Claimed(token) => {
                return transition_claimed_outcome(
                    operations,
                    session,
                    id,
                    token,
                    filter.clone(),
                    update.clone(),
                )
                .await;
            }
            SettlementRoute::ReadPredecessor(fields) => fields,
        };
    let Some(row) = operations
        .find_one(filter.clone())
        .projection(doc! { status_field: 1, lease_field: 1, token_field: 1, expiry_field: 1 })
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    let status = row
        .get_str(status_field)
        .map_err(|_| invalid_status("invalid lifecycle status"))?;
    let token = row.get(token_field).cloned().unwrap_or(Bson::Null);
    let lease = row.get(lease_field).cloned().unwrap_or(Bson::Null);
    let expiry = row.get(expiry_field).cloned().unwrap_or(Bson::Null);
    let observed_token = match &token {
        Bson::Null => StoredLifecycleToken::Absent,
        Bson::String(value) => StoredLifecycleToken::Claim(claim_identity(value)),
        _ => StoredLifecycleToken::WrongType,
    };
    let observed_expiry = match &expiry {
        Bson::Null => StoredLifecycleExpiry::Absent,
        Bson::DateTime(_) => StoredLifecycleExpiry::Date,
        _ => StoredLifecycleExpiry::WrongType,
    };
    let observed_lease = lease.as_document();
    if !lifecycle_predecessor_claim(
        observed_token,
        observed_lease.and_then(|lease| lease.get_str("holder").ok()),
        observed_lease.and_then(|lease| lease.get_i64("op_fence").ok()),
        observed_expiry,
    ) {
        return Ok(false);
    }
    let predecessor = doc! {
        status_field: status,
        lease_field: lease,
        token_field: token,
        expiry_field: expiry,
    };
    let sealed = operations
        .update_one(
            doc! { "$and": [filter.clone(), predecessor] },
            update.clone(),
        )
        .session(session)
        .await?;
    Ok(expired_creation_settled(sealed.matched_count))
}
