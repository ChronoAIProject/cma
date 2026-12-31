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
    fn from(error: SubscriptionError) -> Self {
        Self::Domain(error)
    }
}
impl From<AdmittedError> for Error {
    fn from(error: AdmittedError) -> Self {
        Self::Source(error)
    }
}
impl From<AdmissionRefusal> for Error {
    fn from(error: AdmissionRefusal) -> Self {
        Self::Source(error.into())
    }
}
impl From<CacheDecodeError> for Error {
    fn from(error: CacheDecodeError) -> Self {
        match error {
            CacheDecodeError::Account(error) => Self::Domain(error),
            CacheDecodeError::Refused(error) => error.into(),
        }
    }
}

struct Admitted<'a> {
    manager: &'a CodexSubscriptions,
    owner: &'a SharedOwned<SubjectId>,
    policy: IngressOwnershipPolicy,
}

// formal: blocked — AdmittedOperation and Tokio timeout allocate and run the original bounded refresh. The domain checks precede allocation, and preserve_refresh_result keeps both error categories and the original token owner. | input_domains_require_exact_root_and_optional_attachment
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

    fn is_sign_in_required(error: &Error) -> bool {
        matches!(error, Error::Domain(SubscriptionError::SignInRequired))
    }

    // formal: blocked — SharedOwned supplies the retained SubjectId and the async SubscriptionStore supplies its record. subscription_record_owner compares the exact subjects before polling; source and check preserve the envelope and retained record domains. | engine_owner_must_match_the_retained_owned_identity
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

    fn decode_record(&self, record: &Self::Record) -> Result<Self::Tokens, Error> {
        self.decode_cache(&self.retain_cache(record)?)
    }

    // formal: blocked — The budgeted cache allocation is checked by cache_admitted. refresh_cached_value returns the retained original payload or the existing sign-in refusal. | matching_envelopes_do_not_certify_nested_records_or_caches
    fn retain_cache(&self, record: &Self::Record) -> Result<Self::Cache, Error> {
        crate::rules::refresh_cached_value(
            SubscriptionRecord::cache_admitted(&record.0, &self.policy)?.map(Retained),
            SubscriptionError::SignInRequired.into(),
        )
    }

    // formal: blocked — The Serde/Base64 decoder allocates the admitted tokens, and SharedOwned supplies their exact custody domain to owned_payload. | final_tokens_keep_the_attachment_after_inputs_and_source_drop
    fn decode_cache(&self, cache: &Self::Cache) -> Result<Self::Tokens, Error> {
        let tokens = SubscriptionTokens::from_native_cache_admitted(&cache.0, &self.policy)?;
        check(&tokens, &self.policy)?;
        Ok(Retained(tokens))
    }

    // formal: blocked — SharedOwned, allocation admission and Uuid supply a checked source and admitted holder. The candidate delegates domain and authority preservation to claim_admitted. | pressure_refuses_holder_cache_candidate_and_decoder_before_effects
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

    // formal: blocked — SharedOwned supplies the retained cache. project_cache_update preserves the action and passes the same cache to the checked candidate constructor. | completion_keeps_clears_or_replaces_cache_without_changing_other_authority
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

    // formal: blocked — The async SubscriptionStore CAS and SharedOwned supply the two input domains and the result envelope. check and source gate polling and preserve the unclassified write result. | source_write_failures_keep_their_category_and_stop_after_one_attempt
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

    // formal: blocked — The native adapter supplies the returned cache and its SharedOwned domain. source and check gate polling and retain that exact cache, with domain errors passed back to the engine. | matching_envelopes_do_not_certify_nested_records_or_caches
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
