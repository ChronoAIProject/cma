//! One refresh authority algorithm, with allocation and source work at ports.

use std::{
    borrow::Borrow,
    future::Future,
    time::{Duration, SystemTime},
};

use crate::connections::subscription_store::checked_subscription_record;

use super::{
    CodexSubscriptions, SecretValue, SubjectId, SubscriptionError, SubscriptionRecord,
    SubscriptionTokens, REFRESH_LEASE,
};

#[path = "subscriptions_refresh_admitted.rs"]
pub(super) mod admitted;
#[path = "subscriptions_refresh_legacy.rs"]
mod legacy;
#[path = "subscriptions_refresh_records.rs"]
mod records;
pub(super) struct Legacy<'a>(pub(super) &'a CodexSubscriptions);

pub(in crate::connections) use crate::rules::CacheUpdate;
use crate::rules::{self, RefreshPublication, SubscriptionWrite};

/// Implementations own allocation and I/O, while the engine retains the same
/// account, lease, incarnation and retry decisions for every representation.
pub(super) trait RefreshPort: Sync {
    type Record: Borrow<SubscriptionRecord> + Clone + Send + Sync;
    type Cache: Borrow<SecretValue> + Send + Sync;
    type Tokens: Borrow<SubscriptionTokens> + Send;
    type Error: From<SubscriptionError> + Send;

    fn is_sign_in_required(error: &Self::Error) -> bool;
    fn get(
        &self,
        owner: &SubjectId,
    ) -> impl Future<Output = Result<Option<Self::Record>, Self::Error>> + Send;
    fn decode_record(&self, record: &Self::Record) -> Result<Self::Tokens, Self::Error>;
    fn retain_cache(&self, record: &Self::Record) -> Result<Self::Cache, Self::Error>;
    fn decode_cache(&self, cache: &Self::Cache) -> Result<Self::Tokens, Self::Error>;
    fn claim(
        &self,
        record: &Self::Record,
        lease_lifetime: Duration,
    ) -> Result<Self::Record, Self::Error>;
    fn finish(
        &self,
        record: &Self::Record,
        cache: CacheUpdate<'_, Self::Cache>,
    ) -> Result<Self::Record, Self::Error>;
    fn replace(
        &self,
        expected: &Self::Record,
        next: Self::Record,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn refresh(
        &self,
        record: &Self::Record,
    ) -> impl Future<Output = Result<Self::Cache, Self::Error>> + Send;
}

// formal: core — Preserve the existing cache reference or report sign-in required. | rules::refresh_cached_value
pub(super) fn cache(record: &SubscriptionRecord) -> Result<&SecretValue, SubscriptionError> {
    rules::refresh_cached_value(record.cache.as_ref(), SubscriptionError::SignInRequired)
}

async fn record<P: RefreshPort>(port: &P, owner: &SubjectId) -> Result<P::Record, P::Error> {
    checked_subscription_record(port.get(owner).await, owner)
}

// formal: blocked — RefreshPort, borrowed SecretValue, SystemTime and Tokio sleep supply cache, lease and CAS observations. refresh_cached_value, subscription_cache_changed, reusable_token, wait_for_refresh, owns_refresh, subscription_write and refresh_publication choose reuse, reread or publication. | connections::subscriptions::tests::refresh_cases::completion_cas_is_bounded_and_unknown_write_is_never_retried
pub(super) async fn tokens_within<P: RefreshPort>(
    port: &P,
    owner: &SubjectId,
    force: bool,
    previous_account: Option<&str>,
) -> Result<P::Tokens, P::Error> {
    let mut original_cache: Option<P::Cache> = None;
    loop {
        let current = record(port, owner).await?;
        let current_cache = cache(current.borrow())?;
        let tokens = port.decode_record(&current)?;
        if previous_account.is_some_and(|account| {
            !crate::rules::account_matches(account, &tokens.borrow().account_id)
        }) {
            return Err(SubscriptionError::SignInRequired.into());
        }
        let refreshed_elsewhere = rules::subscription_cache_changed(
            original_cache
                .as_ref()
                .map(|original| original.borrow().expose()),
            current_cache.expose(),
        );
        if rules::reusable_token(
            tokens.borrow().usable_at(SystemTime::now()),
            force,
            refreshed_elsewhere,
        ) {
            return Ok(tokens);
        }
        if original_cache.is_none() {
            original_cache = Some(port.retain_cache(&current)?);
        }
        let lease_remaining = current
            .borrow()
            .refresh_lease
            .as_ref()
            .and_then(|lease| lease.expires_at.duration_since(SystemTime::now()).ok())
            .map(|remaining| remaining.as_nanos());
        if rules::wait_for_refresh(lease_remaining) {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            continue;
        }
        let claimed = port.claim(&current, REFRESH_LEASE)?;
        match rules::subscription_write(port.replace(&current, claimed.clone()).await)? {
            SubscriptionWrite::Committed => {}
            SubscriptionWrite::Reread => continue,
        }
        let mut refreshed = port.refresh(&current).await.and_then(|cache| {
            let renewed = port.decode_cache(&cache)?;
            if !crate::rules::accept_renewed_cache(
                &tokens.borrow().account_id,
                &renewed.borrow().account_id,
                renewed.borrow().usable_at(SystemTime::now()),
            ) {
                return Err(SubscriptionError::InvalidAccount.into());
            }
            Ok(cache)
        });
        // New sign-in and lease replacement both invalidate a stale refresher.
        let mut remaining = rules::subscription_cas_budget();
        while rules::take_subscription_attempt(&mut remaining) {
            let latest = record(port, owner).await?;
            let latest_record = latest.borrow();
            let claimed_record = claimed.borrow();
            if !rules::owns_refresh(
                &latest_record.incarnation,
                &claimed_record.incarnation,
                latest_record
                    .refresh_lease
                    .as_ref()
                    .map(|lease| lease.holder.as_str()),
                claimed_record
                    .refresh_lease
                    .as_ref()
                    .map(|lease| lease.holder.as_str()),
            ) {
                return Err(SubscriptionError::Changed.into());
            }
            let change = rules::refresh_cache_update(
                &refreshed,
                refreshed.as_ref().err().is_some_and(P::is_sign_in_required),
            );
            if let CacheUpdate::Replace(cache) = &change {
                port.decode_cache(cache)?;
            }
            let next = port.finish(&latest, change)?;
            match rules::refresh_publication(port.replace(&latest, next).await, refreshed)? {
                RefreshPublication::Committed(outcome) => return port.decode_cache(&outcome?),
                RefreshPublication::Retry(outcome) => refreshed = outcome,
            }
        }
        return Err(SubscriptionError::Changed.into());
    }
}
