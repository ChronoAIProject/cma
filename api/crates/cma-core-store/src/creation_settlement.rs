//! Same-session lifecycle settlement of linked creation evidence.

use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

pub mod rules;
use crate::creation_expiry::rules::expired_creation_settled;
use crate::stored_value::{self, StoredNull};
use rules::{
    lifecycle_predecessor_claim, lifecycle_settlement_route, SettlementRoute,
    StoredLifecycleExpiry, StoredLifecycleToken,
};

// formal: open — Refuse malformed claim coordinates before a predecessor read or write. | BSON and same-session MongoDB writes | lifecycle_settlement_route and stored_value::readable distinguish absence from corruption before the existing settlement checks. | lifecycle_settlement_route_rule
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
    let [status_field, lease_field, token_field, expiry_field] = match lifecycle_settlement_route(
        stored_value::text(filter.get("lease_token"), StoredNull::IsAbsent),
    ) {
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
        SettlementRoute::Refuse => return Err(invalid_status("invalid lifecycle lease token")),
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
    let (holder, fence) = predecessor_coordinates(&lease).map_err(invalid_status)?;
    if !lifecycle_predecessor_claim(observed_token, holder, fence, observed_expiry) {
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

// formal: open — Decode the original predecessor holder before its fence and refuse either malformed field. | BSON | stored_value::document, text, int64 and readable retain missing and malformed as distinct inputs. | readable_value_rule
fn predecessor_coordinates(lease: &Bson) -> Result<(Option<&str>, Option<i64>), &'static str> {
    let lease = stored_value::readable(
        stored_value::document(Some(lease), StoredNull::IsAbsent),
        "invalid lifecycle operation lease",
    )?;
    let holder = stored_value::readable(
        stored_value::text(
            lease.and_then(|lease| lease.get("holder")),
            StoredNull::IsMalformed,
        ),
        "invalid lifecycle lease holder",
    )?;
    let fence = stored_value::readable(
        stored_value::int64(
            lease.and_then(|lease| lease.get("op_fence")),
            StoredNull::IsMalformed,
        ),
        "invalid lifecycle lease fence",
    )?;
    Ok((holder, fence))
}
