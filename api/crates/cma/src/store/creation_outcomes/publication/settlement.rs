use super::*;

pub(super) async fn settle_lifecycle(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    filter: &Document,
    update: &Document,
) -> Result<bool, GuardedWriteError> {
    if let Ok(token) = filter.get_str("lease_token") {
        return transition_claimed_outcome(
            operations,
            session,
            id,
            token,
            filter.clone(),
            update.clone(),
        )
        .await
        .map(|outcome| outcome == TransitionOutcome::Applied);
    }
    let Some(row) = operations
        .find_one(filter.clone())
        .projection(doc! { "status": 1, "op_lease": 1, "lease_token": 1, "lease_expires_at": 1 })
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    let status = row
        .get_str("status")
        .map_err(|_| GuardedWriteError::Invalid("invalid lifecycle status".into()))?;
    let token = row.get("lease_token").cloned().unwrap_or(Bson::Null);
    let lease = row.get("op_lease").cloned().unwrap_or(Bson::Null);
    let expiry = row.get("lease_expires_at").cloned().unwrap_or(Bson::Null);
    match &token {
        Bson::String(token) => {
            let matches = claim_identity(token).is_some_and(|(holder, fence)| {
                lease.as_document().is_some_and(|lease| {
                    lease.get_str("holder").ok() == Some(holder)
                        && lease.get_i64("op_fence").ok() == Some(fence)
                })
            });
            if !matches || expiry.as_datetime().is_none() {
                return Ok(false);
            }
        }
        Bson::Null if expiry == Bson::Null => {}
        _ => return Ok(false),
    }
    let predecessor = doc! {
        "status": status,
        "op_lease": lease,
        "lease_token": token,
        "lease_expires_at": expiry,
    };
    let sealed = operations
        .update_one(
            doc! { "$and": [filter.clone(), predecessor] },
            update.clone(),
        )
        .session(session)
        .await?;
    Ok(sealed.matched_count == 1)
}
