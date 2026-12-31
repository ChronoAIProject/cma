use super::records::RecordChange;
use super::*;

impl RefreshPort for Legacy<'_> {
    type Record = SubscriptionRecord;
    type Cache = SecretValue;
    type Tokens = SubscriptionTokens;
    type Error = SubscriptionError;

    // formal: no decision — Forward the native provider's original domain error.
    fn domain_error(error: &Self::Error) -> Option<SubscriptionError> {
        Some(*error)
    }

    // formal: no decision — Forward the original owner and store read unchanged.
    async fn get(&self, owner: &SubjectId) -> Result<Option<Self::Record>, Self::Error> {
        self.0.store.get(owner).await
    }

    // formal: core — Decode only the original retained cache selected by the cache rule. | rules::refresh_cached_value
    fn decode_record(&self, record: &Self::Record) -> Result<Self::Tokens, Self::Error> {
        SubscriptionTokens::from_native_cache(cache(record)?)
    }

    // formal: core — Select the present record cache before taking its owned copy. | rules::refresh_cached_value
    fn retain_cache(&self, record: &Self::Record) -> Result<Self::Cache, Self::Error> {
        Ok(cache(record)?.clone())
    }

    // formal: no decision — Forward the supplied cache to the native decoder and carry its result.
    fn decode_cache(&self, cache: &Self::Cache) -> Result<Self::Tokens, Self::Error> {
        SubscriptionTokens::from_native_cache(cache)
    }

    // formal: core — Generate a holder and apply the checked claim transition to the source record. | rules::build_refresh_record
    fn claim(
        &self,
        record: &Self::Record,
        lease_lifetime: Duration,
    ) -> Result<Self::Record, Self::Error> {
        let holder = uuid::Uuid::new_v4().to_string();
        Ok(RecordChange::Claim {
            holder: &holder,
            lease_lifetime,
        }
        .build(record))
    }

    // formal: core — Forward the original cache action and current record to the checked finish transition. | rules::build_refresh_record
    fn finish(
        &self,
        record: &Self::Record,
        cache: CacheUpdate<'_, Self::Cache>,
    ) -> Result<Self::Record, Self::Error> {
        Ok(RecordChange::Finish(cache).build(record))
    }

    // formal: no decision — Forward the exact comparison record and replacement and preserve the store outcome.
    async fn replace(
        &self,
        expected: &Self::Record,
        next: Self::Record,
    ) -> Result<bool, Self::Error> {
        self.0.store.replace(expected, next).await
    }

    // formal: core — Call the native provider with the original selected cache or return its missing-cache refusal. | rules::refresh_cached_value
    async fn refresh(&self, record: &Self::Record) -> Result<Self::Cache, Self::Error> {
        self.0.native.refresh(cache(record)?).await
    }
}
