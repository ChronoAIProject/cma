use super::*;
use crate::store::sandbox_admission::atomic_create::{
    single_home_dispatch, HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN,
};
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
    let marker = single_home_dispatch(target.marker()?);
    let mut query = doc! {
        "_id": &debt.sandbox_id, "owner": debt.owner_id.as_str(), "op_lease.op_id":&origin.op_id,
        "$expr":{"$eq":[{"$ifNull":["$op_lease.admitted_fence", "$op_lease.op_fence"]}, signed(origin.op_fence)?]},
        HOME_DISPATCH: &marker,
    };
    if let DebtPayload::Home(home) = &debt.payload {
        super::home_state::validate_home(home, origin)?;
        if target.operation_id != origin.op_id
            || target.origin_fence != origin.op_fence
            || target.request != home.home
            || home.home.policy.is_native_vct()
            || !matches!(&origin.resource, DebtResource::Sandbox(id) if id == &origin.sandbox_id)
        {
            return Err(WriterError::Invalid("failed Create Home origin mismatch"));
        }
        let receipt = encode(
            home.receipt
                .as_ref()
                .ok_or(WriterError::Invalid("missing Home receipt"))?,
        )?;
        query.extend(doc! {
            "status":"failed", "record.status":"failed", "op_lease.op_kind":"provision_sandbox",
            "op_lease.phase":"fencing_rollback", "runtime_generation": signed(target.runtime_generation)?,
            "record.lifecycle.home.request":encode(&home.home)?, "record.lifecycle.home.receipt":&receipt,
            "op_create_home_ack.home.receipt": &receipt, HOME_SINGLE_SEND_ORIGIN: marker,
            "owner_slot_release_origin.op_id":&origin.op_id, "owner_slot_release_origin.op_fence":signed(origin.op_fence)?,
            "$and":[{"$expr":{"$eq":["$op_terminal_result.op_fence", "$op_lease.op_fence"]}},
                {"op_terminal_result.op_fence":{"$type":"long"}}],
        });
    } else {
        query.extend(doc! {"status":"retiring", "op_lease.op_kind":"retire_sandbox"});
    }
    Ok(query)
}

impl OutboxDebtStore {
    /// A confirmed ordinary rollback debt can use only its own acknowledged PVC.
    pub(crate) async fn failed_create_home_dispatch(
        &self,
        debt: &DebtCandidate,
        home: &HomeTarget,
    ) -> Result<Option<DispatchedHome>, WriterError> {
        let origin = debt
            .origin
            .as_ref()
            .ok_or(WriterError::Invalid("missing Create origin"))?;
        let Some(row) = self
            .sandboxes
            .find_one(doc! {"_id": &debt.sandbox_id, "owner":debt.owner_id.as_str()})
            .projection(doc! {"runtime_generation":1})
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(DispatchedHome {
            request: home.home.clone(),
            operation_id: origin.op_id.clone(),
            origin_fence: origin.op_fence,
            runtime_generation: u64::try_from(integer(&row, "runtime_generation")?)
                .map_err(|_| WriterError::Invalid("Create runtime generation"))?,
        }))
    }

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
