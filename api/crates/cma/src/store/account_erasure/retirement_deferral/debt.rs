use super::*;
use crate::store::outbox_debts::{OutboxDebtStore, SealedCredentialAuthority, WriterError};
use layer2_core::{SandboxId, SubjectId};
use std::collections::BTreeSet;

mod to_cma_sandbox_ops;
pub(in crate::store) use to_cma_sandbox_ops::supplemental_debt_key;
pub(super) use to_cma_sandbox_ops::supplemental_key;
pub(in crate::store) use to_cma_sandbox_ops::SUPPLEMENT;

pub(super) async fn supplements_are_settled(
    db: &Database,
    session: &mut ClientSession,
    seal: &Seal,
    keys: &Bson,
) -> Result<bool, ApplyError> {
    let keys = keys
        .as_array()
        .ok_or_else(|| invalid("supplemental retirement credential keys"))?;
    let mut outstanding = keys
        .iter()
        .map(Bson::as_str)
        .collect::<Option<BTreeSet<_>>>()
        .ok_or_else(|| invalid("supplemental retirement credential key"))?;
    if outstanding.len() != keys.len() {
        return Err(invalid("duplicate supplemental retirement credentials"));
    }
    let receipt = &seal.receipt;
    let fence = i64::try_from(receipt.op_fence).map_err(|_| invalid("retirement seal fence"))?;
    let debts = majority_collection::<Document>(db, OUTBOX_DEBTS);
    let outbox = OutboxDebtStore::new(db);
    let mut rows = debts
        .find(doc! {
            "_id": {"$in": keys},
            "sandbox_id": receipt.sandbox_id.as_str(), "owner_id": receipt.owner.as_str(),
            "op_id": &receipt.op_id, "op_fence": fence,
            "status": "settled",
        })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    while let Some(row) = rows
        .next(session)
        .await
        .transpose()
        .map_err(ApplyError::Driver)?
    {
        let Some(key) = supplemental_debt_key(&row)
            .map_err(|_| invalid("supplemental retirement credential identity"))?
        else {
            return Ok(false);
        };
        let valid_receipt = outbox
            .reference_settled(session, &row, None)
            .await
            .map_err(|error| match error {
                WriterError::Mongo(error) => ApplyError::Driver(error),
                _ => invalid("supplemental retirement credential settlement"),
            })?;
        if !valid_receipt || !outstanding.remove(key.as_str()) {
            return Ok(false);
        }
    }
    Ok(outstanding.is_empty())
}
