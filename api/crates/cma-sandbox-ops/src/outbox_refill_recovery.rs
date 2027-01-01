//! Recover prepared refill guards after their original creator has departed.

use futures_util::{Stream, StreamExt as _};

use crate::outbox_debt_rules::refill_guard;
use crate::outbox_refill_rules::{
    refill_after_activation, refill_claim_source, refill_creator_uuid, refill_departure,
    refill_prepared_creator, refill_scope, RefillPayload,
};
use crate::outbox_stored_identity_rules::stored_debt_key_matches;

pub struct RefillCandidate<O> {
    pub debt_key: String,
    pub shard: u16,
    pub origin: Option<O>,
    pub payload: RefillPayload,
}

#[async_trait::async_trait]
pub trait RefillRecoveryPort: Sync {
    type Error: Send;
    type Filter: Send + Sync;
    type Registry: Send + Sync;
    type Row: Send;
    type Rows: Stream<Item = Result<Self::Row, Self::Error>> + Send + Unpin;
    type Origin: Send + Sync;

    fn filter(&self, buckets: &[u16], local_member: &str) -> Result<Self::Filter, Self::Error>;
    async fn creators(&self, filter: &Self::Filter) -> Result<Vec<Option<String>>, Self::Error>;
    fn registry(&self) -> Result<Self::Registry, Self::Error>;
    async fn expiry_confirmed(&self, registry: &Self::Registry, creator: &str) -> Option<bool>;
    async fn rows(
        &self,
        filter: Self::Filter,
        departed: Vec<String>,
        limit: u16,
    ) -> Result<Self::Rows, Self::Error>;
    fn candidate(&self, row: &Self::Row) -> Result<RefillCandidate<Self::Origin>, Self::Error>;
    fn creator<'a>(&self, row: &'a Self::Row) -> Option<&'a str>;
    fn claim_key(&self, origin: &Self::Origin) -> String;
    async fn activate(&self, debt_key: &str, now_ms: i64) -> Result<(), Self::Error>;
}

// formal: blocked — Await the scoped MongoDB, membership and guarded write ports. The refill rules qualify the original creator, claim, shard and remaining successful writes. | outbox_refill_recovery::refill_activation_preserves_current_shard_and_write_cap
pub async fn recover_refills<P: RefillRecoveryPort>(
    port: &P,
    buckets: &[u16],
    member: &str,
    current: impl Fn(u16) -> bool,
    limit: u16,
    now_ms: i64,
) -> Result<(), P::Error> {
    if !refill_scope(buckets, limit) {
        return Ok(());
    }
    let filter = port.filter(buckets, member)?;
    let creators = port.creators(&filter).await?;
    if creators.is_empty() {
        return Ok(());
    }
    let registry = port.registry()?;
    let mut departed = Vec::new();
    for creator in creators.into_iter().flatten() {
        if refill_creator_uuid(&creator)
            && refill_departure(port.expiry_confirmed(&registry, &creator).await)
        {
            departed.push(creator);
        }
    }
    if departed.is_empty() {
        return Ok(());
    }
    let mut rows = port.rows(filter, departed, limit).await?;
    let mut remaining = limit;
    while let Some(row) = rows.next().await.transpose()? {
        let Ok(candidate) = port.candidate(&row) else {
            continue;
        };
        let Some((origin, prepared, observed_key)) =
            refill_claim_source(candidate.origin, candidate.payload)
        else {
            continue;
        };
        let creator = port.creator(&row);
        if !refill_prepared_creator(creator, prepared) {
            continue;
        }
        let exact_claim = stored_debt_key_matches(&observed_key, &port.claim_key(&origin));
        let current_bucket = exact_claim && current(candidate.shard);
        if !refill_guard(creator.is_some(), prepared, exact_claim, current_bucket) {
            continue;
        }
        port.activate(&candidate.debt_key, now_ms).await?;
        let Some(next) = refill_after_activation(remaining) else {
            break;
        };
        remaining = next;
    }
    Ok(())
}
