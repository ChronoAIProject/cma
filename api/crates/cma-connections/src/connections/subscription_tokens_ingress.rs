use super::{
    CacheDecodeError, SecretValue, SubscriptionError, SubscriptionTokens, MAX_CACHE_BYTES,
};
use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};

impl From<AdmissionRefusal> for CacheDecodeError {
    fn from(error: AdmissionRefusal) -> Self {
        Self::Refused(error)
    }
}

impl SubscriptionTokens {
    /// The cache reader must own the plaintext before passing it here.
    /// Parsing and returned credential copies have separate allocation custody.
    pub(crate) fn from_native_cache_admitted(
        cache: &SharedOwned<SecretValue>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<Self>, CacheDecodeError> {
        if !cache.shares_custody_domain(policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "subscription cache ownership",
            }
            .into());
        }
        let bytes = cache.expose().len();
        if bytes > MAX_CACHE_BYTES {
            return Err(CacheDecodeError::Account(SubscriptionError::InvalidAccount));
        }
        let mut storage = policy.admit(IngressClass::Data, decode_plan(bytes)?)?;
        let tokens = Self::from_native_cache(cache).map_err(CacheDecodeError::Account)?;
        let retained = AllocationPlan::checked(
            "subscription token result",
            &[
                sizing::shared_owner_bytes::<Self>(),
                // from_native_cache clones a String, whose new capacity is len.
                tokens.access_token.expose().len(),
                tokens.account_id.capacity(),
                tokens.plan_type.as_ref().map_or(0, String::capacity),
            ],
        )?;
        let result = storage.split_admitted(retained)?.initialize(|| tokens);
        // Parsing, decoding and diagnostic scratch is gone before reuse.
        drop(storage);
        Ok(result)
    }
}

// formal: blocked — Supply the actual word and shared-owner layouts to the verified decoder peak; AllocationPlan stores the admitted total. | admitted_cache_preserves_credentials_expiry_and_redaction
fn decode_plan(bytes: usize) -> Result<AllocationPlan, AdmissionRefusal> {
    use crate::rules::{cache_decode_bytes, CacheDecodeSizeError};
    let requested = cache_decode_bytes(
        bytes,
        size_of::<usize>(),
        sizing::shared_owner_bytes::<SubscriptionTokens>(),
    )
    .map_err(|error| AdmissionRefusal::InvalidPlan {
        phase: match error {
            CacheDecodeSizeError::Layout => "subscription cache decode layout",
            CacheDecodeSizeError::Total => "subscription cache decode",
        },
    })?;
    AllocationPlan::checked("subscription cache decode", &[requested])
}

#[cfg(test)]
#[path = "subscription_tokens_ingress_tests.rs"]
mod tests;
