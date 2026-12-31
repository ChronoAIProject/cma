use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy, SharedOwned,
};

use super::{
    CacheUpdate, CodexSubscriptions, Duration, RefreshPort, SecretValue, SubjectId,
    SubscriptionError, SubscriptionRecord, SubscriptionTokens,
};
use crate::connections::{
    subscription_store::SubscriptionOperation, subscription_tokens::CacheDecodeError,
};

#[path = "subscriptions_refresh_custody.rs"]
mod custody;
use crate::rules::{
    preserve_refresh_result, project_cache_update, AdmittedRefreshOutcome, RefreshSourceFailure,
};
use custody::{check, invalid, source, Retained};

type Error = RefreshSourceFailure<SubscriptionError, AdmittedError>;

impl From<SubscriptionError> for Error {
    // formal: no decision — Carry the original subscription failure in its domain variant.
    fn from(error: SubscriptionError) -> Self {
        Self::Domain(error)
    }
}
impl From<AdmittedError> for Error {
    // formal: no decision — Carry the original admitted failure in its source variant.
    fn from(error: AdmittedError) -> Self {
        Self::Source(error)
    }
}
impl From<AdmissionRefusal> for Error {
    // formal: no decision — Wrap the original adapter refusal in the source error.
    fn from(error: AdmissionRefusal) -> Self {
        Self::Source(error.into())
    }
}
impl From<CacheDecodeError> for Error {
    // formal: core — Preserve the original domain error or the original adapter refusal. | rules::refresh_cache_error
    fn from(error: CacheDecodeError) -> Self {
        match crate::rules::refresh_cache_error(error) {
            RefreshSourceFailure::Domain(error) => Self::Domain(error),
            RefreshSourceFailure::Source(error) => Self::Source(error.into()),
        }
    }
}

struct Admitted<'a> {
    manager: &'a CodexSubscriptions,
    owner: &'a SharedOwned<SubjectId>,
    policy: IngressOwnershipPolicy,
}

// formal: core — Check the input domains before allocation. Apply the exact success, timeout or error plan after Tokio returns and check successful token custody. | rules::preserve_refresh_result
pub(in crate::connections::subscriptions) fn tokens<'a>(
    manager: &'a CodexSubscriptions,
    owner: &'a SharedOwned<SubjectId>,
    force: bool,
    previous_account: Option<&'a SharedOwned<String>>,
    policy: &IngressOwnershipPolicy,
) -> Result<SubscriptionOperation<'a, SharedOwned<SubscriptionTokens>>, AdmittedError> {
    check(owner, policy)?;
    if let Some(previous) = previous_account {
        check(previous, policy)?;
    }
    let port = Admitted {
        manager,
        owner,
        policy: policy.clone(),
    };
    // Payload copies admit independently. The compiler-sized outer future and
    // scope retain inline engine state; timer/executor storage is separate.
    AdmittedOperation::from_owned(
        policy,
        IngressClass::Data,
        AllocationPlan::checked("subscription refresh orchestration", &[0])?,
        move |scope| async move {
            let completed = tokio::time::timeout(
                super::super::REFRESH_BUDGET,
                super::tokens_within(&port, owner, force, previous_account.map(|p| p.as_str())),
            )
            .await;
            let result = match preserve_refresh_result(completed.ok()) {
                AdmittedRefreshOutcome::Tokens(tokens) => {
                    check(&tokens.0, &port.policy)?;
                    Ok(tokens.0)
                }
                AdmittedRefreshOutcome::Domain(error) => Err(error),
                AdmittedRefreshOutcome::Source(error) => {
                    return Err(custody::error(error, &port.policy))
                }
                AdmittedRefreshOutcome::TimedOut => Err(SubscriptionError::Unavailable),
            };
            Ok(scope.initialize_owned(|| result))
        },
    )
}

impl RefreshPort for Admitted<'_> {
    type Record = Retained<SubscriptionRecord>;
    type Cache = Retained<SecretValue>;
    type Tokens = Retained<SubscriptionTokens>;
    type Error = Error;

    // formal: core — Carry the exact domain error from the admitted error envelope. | rules::refresh_domain_error
    fn domain_error(error: &Error) -> Option<SubscriptionError> {
        crate::rules::refresh_domain_error(error).copied()
    }

    // formal: core — Compare the exact retained and requested subjects before polling; check the operation, result and record domains. | rules::subscription_record_owner
    async fn get(&self, owner: &SubjectId) -> Result<Option<Self::Record>, Error> {
        check(self.owner, &self.policy)?;
        if !crate::rules::subscription_record_owner(owner.as_str(), Some(self.owner.as_str())) {
            return Err(invalid().into());
        }
        let result = source(
            self.manager.store.get_admitted(self.owner, &self.policy),
            &self.policy,
        )
        .await?;
        match &*result {
            Ok(record) => record
                .as_ref()
                .map(|record| {
                    check(record, &self.policy)?;
                    Ok(Retained(record.clone()))
                })
                .transpose(),
            Err(error) => Err((*error).into()),
        }
    }

    // formal: no decision — Pass the cache selected by the retained path to the existing checked decoder.
    fn decode_record(&self, record: &Self::Record) -> Result<Self::Tokens, Error> {
        self.decode_cache(&self.retain_cache(record)?)
    }

    // formal: core — Select the admitted cache copy or the existing sign-in refusal. | rules::refresh_cached_value
    fn retain_cache(&self, record: &Self::Record) -> Result<Self::Cache, Error> {
        crate::rules::refresh_cached_value(
            SubscriptionRecord::cache_admitted(&record.0, &self.policy)?.map(Retained),
            SubscriptionError::SignInRequired.into(),
        )
    }

    // formal: core — Check the exact domain of the tokens returned by the admitted Serde/Base64 decoder. | rules::owned_payload
    fn decode_cache(&self, cache: &Self::Cache) -> Result<Self::Tokens, Error> {
        let tokens = SubscriptionTokens::from_native_cache_admitted(&cache.0, &self.policy)?;
        check(&tokens, &self.policy)?;
        Ok(Retained(tokens))
    }

    // formal: core — Check the original record before admitting a holder and passing both to the checked candidate constructor. | rules::admitted_refresh_claim
    fn claim(
        &self,
        record: &Self::Record,
        lease_lifetime: Duration,
    ) -> Result<Self::Record, Error> {
        check(&record.0, &self.policy)?;
        let holder = self
            .policy
            .admit(
                IngressClass::Data,
                AllocationPlan::checked(
                    "subscription refresh holder",
                    &[sizing::shared_owner_bytes::<String>(), 36],
                )?,
            )?
            .initialize(|| uuid::Uuid::new_v4().to_string());
        Ok(Retained(SubscriptionRecord::claim_admitted(
            &record.0,
            &holder,
            lease_lifetime,
            &self.policy,
        )?))
    }

    // formal: core — Keep the original cache action and borrow the exact retained replacement before the candidate constructor. | rules::project_cache_update
    fn finish(
        &self,
        record: &Self::Record,
        cache: CacheUpdate<'_, Self::Cache>,
    ) -> Result<Self::Record, Error> {
        let cache = project_cache_update(cache, |value| Ok::<_, Error>(&value.0))?;
        Ok(Retained(SubscriptionRecord::finish_admitted(
            &record.0,
            cache,
            &self.policy,
        )?))
    }

    // formal: core — Check record, operation and result domains around the store CAS and forward its original acknowledgement or error. | rules::owned_payload
    async fn replace(&self, expected: &Self::Record, next: Self::Record) -> Result<bool, Error> {
        check(&expected.0, &self.policy)?;
        check(&next.0, &self.policy)?;
        let result = source(
            self.manager
                .store
                .replace_admitted(&expected.0, &next.0, &self.policy),
            &self.policy,
        )
        .await?;
        (*result).map_err(Into::into)
    }

    // formal: core — Check source envelope and returned cache domains before retaining the exact native result. | rules::owned_payload
    async fn refresh(&self, record: &Self::Record) -> Result<Self::Cache, Error> {
        let cache = self.retain_cache(record)?;
        let result = source(
            self.manager.native.refresh_admitted(&cache.0, &self.policy),
            &self.policy,
        )
        .await?;
        match &*result {
            Ok(cache) => {
                check(cache, &self.policy)?;
                Ok(Retained(cache.clone()))
            }
            Err(error) => Err((*error).into()),
        }
    }
}

#[cfg(test)]
#[path = "subscriptions_refresh_admitted_tests.rs"]
mod tests;
