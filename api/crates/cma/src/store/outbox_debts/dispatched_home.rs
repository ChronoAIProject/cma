use super::*;
use crate::store::sandbox_admission::atomic_create::{single_home_dispatch, HOME_DISPATCH};
use layer3_adapter::{HomeDeleteReceipt, HomeProvisionReceipt};

fn filter(debt: &DebtCandidate, target: &DispatchedHome) -> Result<Document, WriterError> {
    let origin = debt
        .origin
        .as_ref()
        .ok_or(WriterError::Invalid("missing Home retirement origin"))?;
    if origin.sandbox_id.as_str() != debt.sandbox_id
        || origin.owner_id != debt.owner_id
        || origin.debt_key(CompensationDebtKind::HomeStorageRelease) != debt.debt_key
    {
        return Err(WriterError::Invalid("Home retirement origin mismatch"));
    }
    Ok(doc! {
        "_id": &debt.sandbox_id, "owner": debt.owner_id.as_str(), "status": "retiring",
        "op_lease.op_id":&origin.op_id, "op_lease.op_kind":"retire_sandbox",
        "$expr":{"$eq":[{"$ifNull":["$op_lease.admitted_fence", "$op_lease.op_fence"]}, signed(origin.op_fence)?]},
        HOME_DISPATCH: single_home_dispatch(target.marker()?),
    })
}

impl OutboxDebtStore {
    pub(crate) async fn dispatched_home_receipts(
        &self,
        debt: &DebtCandidate,
        target: &DispatchedHome,
    ) -> Result<Option<(HomeProvisionReceipt, Option<HomeDeleteReceipt>)>, WriterError> {
        let Some(row) = self
            .sandboxes
            .find_one(filter(debt, target)?)
            .projection(doc! {"op_create_home_ack":1, "op_create_home_delete_ack":1})
            .await?
        else {
            return Ok(None);
        };
        let Some(created) = optional_document(&row, "op_create_home_ack")? else {
            return Ok(None);
        };
        Ok(Some((
            decode(created)?,
            optional_document(&row, "op_create_home_delete_ack")?
                .map(decode)
                .transpose()?,
        )))
    }

    pub(crate) async fn retain_home_delete_ack(
        &self,
        debt: &DebtCandidate,
        target: &DispatchedHome,
        delete: &HomeDeleteReceipt,
    ) -> Result<bool, WriterError> {
        let mut predicate = filter(debt, target)?;
        let deleted = encode(delete)?;
        predicate.insert("op_create_home_ack", encode(delete.original())?);
        predicate.insert(
            "$or",
            vec![
                doc! {"op_create_home_delete_ack":{"$exists":false}},
                doc! {"op_create_home_delete_ack":&deleted},
            ],
        );
        Ok(self
            .sandboxes
            .update_one(
                predicate,
                doc! {"$set":{"op_create_home_delete_ack":deleted}},
            )
            .await?
            .matched_count
            == 1)
    }
}
