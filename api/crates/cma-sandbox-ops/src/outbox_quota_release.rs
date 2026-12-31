//! Verify and acknowledge the original owner-slot quota release.

use mongodb::bson::{Bson, Document};

use crate::outbox_quota_release_rules::{
    quota_acknowledgement, quota_historical_fence, quota_historical_lineage,
    quota_historical_source, quota_native_lineage, quota_owner_fence, quota_positive_fence,
    quota_release_flag, quota_release_operation, quota_release_shape, quota_updated_once,
    QuotaOperation, SlotReleaseFlag,
};

pub trait QuotaReleaseFields {
    type Error: Send;

    fn invalid(reason: &'static str) -> Self::Error;
    fn integer(row: &Document, field: &str) -> Result<i64, Self::Error>;
    fn text<'a>(row: &'a Document, field: &str) -> Result<&'a str, Self::Error>;
    fn checked_text(value: &str) -> Result<(), Self::Error>;
    fn optional_document<'a>(
        row: &'a Document,
        field: &str,
    ) -> Result<Option<&'a Document>, Self::Error>;
    fn fence(row: &Document) -> Result<u64, Self::Error>;
    fn signed(value: u64) -> Result<i64, Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuotaReleaseOrigin<'a> {
    pub operation: Option<&'a str>,
    pub fence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaFence {
    Current,
    Stale,
    Superseded,
}

#[async_trait::async_trait]
pub trait QuotaReleasePort: QuotaReleaseFields + Sync {
    type Transaction: Send;
    type Rows: Send;

    fn released_filter(&self, owner: &str) -> Document;
    async fn owner_fence(
        &self,
        tx: &mut Self::Transaction,
        owner: &str,
    ) -> Result<i64, Self::Error>;
    async fn scan(
        &self,
        tx: &mut Self::Transaction,
        filter: &Document,
    ) -> Result<Self::Rows, Self::Error>;
    async fn next(
        &self,
        tx: &mut Self::Transaction,
        rows: &mut Self::Rows,
    ) -> Result<Option<Document>, Self::Error>;
    async fn check_fence(
        &self,
        tx: &mut Self::Transaction,
        id: &str,
        fence: u64,
    ) -> Result<QuotaFence, Self::Error>;
    async fn acknowledge(
        &self,
        tx: &mut Self::Transaction,
        filter: &Document,
        row: &Document,
        id: &str,
        origin: QuotaReleaseOrigin<'_>,
    ) -> Result<u64, Self::Error>;
    fn superseded(&self) -> Self::Error;
    fn stale_fence(&self) -> Self::Error;
}

// formal: blocked — Read the original BSON acknowledgement and owner-slot release evidence. Calls quota_release_flag, quota_release_shape and quota_acknowledgement. | outbox_quota_release::quota_acknowledgement_preserves_bson_error_order
pub fn verify_quota_release<P: QuotaReleaseFields>(row: &Document) -> Result<bool, P::Error> {
    let flag = match row.get("owner_slot_released") {
        Some(Bson::Boolean(value)) => Ok(Some(*value)),
        None => Ok(None),
        _ => Err(()),
    };
    match quota_release_flag(flag) {
        SlotReleaseFlag::Released => {}
        SlotReleaseFlag::Unreleased => return Ok(false),
        SlotReleaseFlag::Malformed => return Err(P::invalid("owner slot release flag")),
    }
    let Some(acknowledgement) = P::optional_document(row, "quota_release_acknowledgement")? else {
        return Ok(false);
    };
    let release = original_quota_release::<P>(row, P::optional_document(row, "op_lease")?)?;
    if !quota_release_shape(acknowledgement.len()) {
        return Ok(false);
    }
    let actual_fence = P::integer(acknowledgement, "origin_fence")?;
    let expected_fence = P::signed(release.fence)?;
    Ok(quota_acknowledgement(
        observe_operation(acknowledgement),
        release.operation,
        actual_fence,
        expected_fence,
    ))
}

// formal: blocked — Read the original BSON release, lease and historical work fields in order. Calls quota_release_operation, quota_positive_fence, quota_native_lineage, quota_historical_lineage and quota_historical_source. | outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
pub fn original_quota_release<'a, P: QuotaReleaseFields>(
    row: &'a Document,
    lease: Option<&Document>,
) -> Result<QuotaReleaseOrigin<'a>, P::Error> {
    if let Some(stored) = P::optional_document(row, "owner_slot_release_origin")? {
        if !quota_release_shape(stored.len()) {
            return Err(P::invalid("slot release origin fields"));
        }
        let operation = quota_release_operation(observe_operation(stored))
            .ok_or_else(|| P::invalid("slot release operation"))?;
        if let Some(operation) = operation {
            P::checked_text(operation)?;
        }
        let fence = P::fence(stored)?;
        if !quota_positive_fence(fence) {
            return Err(P::invalid("slot release fence"));
        }
        if let Some(operation) = operation {
            let lease = lease.ok_or_else(|| P::invalid("native slot release without lease"))?;
            let current_op = P::text(lease, "op_id")?;
            let current_fence = P::fence(lease)?;
            let admitted = if lease.contains_key("admitted_fence") {
                Some(P::integer(lease, "admitted_fence")?)
            } else {
                None
            };
            if !quota_native_lineage(operation, current_op, fence, admitted, current_fence)
                .ok_or_else(|| P::invalid("admitted release fence"))?
            {
                return Err(P::invalid("slot release lineage"));
            }
        } else if !quota_historical_lineage(fence, historical_release_fence::<P>(row)?) {
            return Err(P::invalid("historical slot release lineage"));
        }
        return Ok(QuotaReleaseOrigin { operation, fence });
    }
    if lease.is_some() || !quota_historical_source(P::text(row, "status")?) {
        return Err(P::invalid("missing original slot release"));
    }
    Ok(QuotaReleaseOrigin {
        operation: None,
        fence: historical_release_fence::<P>(row)?,
    })
}

// formal: blocked — Read the historical nested BSON work fence for quota_historical_fence. | outbox_quota_release::quota_origin_preserves_native_and_historical_lineage
fn historical_release_fence<P: QuotaReleaseFields>(row: &Document) -> Result<u64, P::Error> {
    let work = row
        .get_document("record")
        .ok()
        .and_then(|record| record.get_document("work").ok())
        .ok_or_else(|| P::invalid("historical release fence"))?;
    quota_historical_fence(P::integer(work, "next_fence")?)
        .ok_or_else(|| P::invalid("historical release fence"))
}

// formal: blocked — Project the actual BSON string, explicit null, missing or malformed operation field. | outbox_quota_release::quota_acknowledgement_preserves_bson_error_order
fn observe_operation(row: &Document) -> QuotaOperation<'_> {
    match row.get("op_id") {
        Some(Bson::Null) => QuotaOperation::Historical,
        Some(Bson::String(operation)) => QuotaOperation::Native(operation),
        None => QuotaOperation::Missing,
        _ => QuotaOperation::Malformed,
    }
}

// formal: blocked — Await the original owner admission, release cursor, fence and CAS using one session. Calls original_quota_release, quota_owner_fence and quota_updated_once. | outbox_quota_release::quota_offset_keeps_original_session_and_cas_order
pub async fn acknowledge_quota_release<P: QuotaReleasePort>(
    port: &P,
    tx: &mut P::Transaction,
    owner: &str,
) -> Result<u64, P::Error> {
    P::checked_text(owner)?;
    if !quota_owner_fence(port.owner_fence(tx, owner).await?) {
        return Err(P::invalid("owner admission fence"));
    }
    let filter = port.released_filter(owner);
    let mut rows = port.scan(tx, &filter).await?;
    let mut acknowledged = 0;
    while let Some(row) = port.next(tx, &mut rows).await? {
        let id = P::text(&row, "_id")?;
        let lease = P::optional_document(&row, "op_lease")?;
        let release = original_quota_release::<P>(&row, lease)?;
        if let Some(lease) = lease {
            match port.check_fence(tx, id, P::fence(lease)?).await? {
                QuotaFence::Current => {}
                QuotaFence::Stale => return Err(port.stale_fence()),
                QuotaFence::Superseded => return Err(port.superseded()),
            }
        }
        if !quota_updated_once(port.acknowledge(tx, &filter, &row, id, release).await?) {
            return Err(port.superseded());
        }
        acknowledged += 1;
    }
    Ok(acknowledged)
}
