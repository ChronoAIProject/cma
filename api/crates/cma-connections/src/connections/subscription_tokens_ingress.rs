use super::{CacheDecodeError, SecretValue, SubscriptionError, SubscriptionTokens};
use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    ReservationBundle, SharedOwned,
};

impl From<AdmissionRefusal> for CacheDecodeError {
    // formal: no decision — Carry the original admission refusal.
    fn from(error: AdmissionRefusal) -> Self {
        Self::Refused(error)
    }
}

impl SubscriptionTokens {
    /// The cache reader must own the plaintext before passing it here.
    /// Parsing and returned credential copies have separate allocation custody.
    // formal: blocked — SharedOwned supplies custody before the checked length and Serde decoding. subscription_result_bytes fixes the retained charge before the ingress reservation splits. | admitted_cache_preserves_credentials_expiry_and_redaction
    pub(crate) fn from_native_cache_admitted(
        cache: &SharedOwned<SecretValue>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<Self>, CacheDecodeError> {
        let cache = crate::rules::owned_payload(cache.shares_custody_domain(policy), cache).ok_or(
            AdmissionRefusal::InvalidPlan {
                phase: "subscription cache ownership",
            },
        )?;
        let bytes = cache.expose().len();
        if !crate::rules::native_cache_length_fits(bytes) {
            return Err(CacheDecodeError::Account(SubscriptionError::InvalidAccount));
        }
        let mut storage = policy.admit(IngressClass::Data, decode_plan(bytes)?)?;
        let tokens = Self::from_native_cache(cache).map_err(CacheDecodeError::Account)?;
        let result = retain_subscription_tokens(&mut storage, tokens)?;
        // Parsing, decoding and diagnostic scratch is gone before reuse.
        drop(storage);
        Ok(result)
    }
}

// formal: blocked — String capacity, SharedOwned layout and ReservationBundle expose storage effects to subscription_result_bytes before transferring the same decoded object. | retained_subscription_charge_uses_the_actual_string_capacities
fn retain_subscription_tokens(
    storage: &mut ReservationBundle,
    tokens: SubscriptionTokens,
) -> Result<SharedOwned<SubscriptionTokens>, AdmissionRefusal> {
    let retained = crate::rules::subscription_result_bytes(
        sizing::shared_owner_bytes::<SubscriptionTokens>(),
        // from_native_cache clones a String, whose new capacity is len.
        tokens.access_token.expose().len(),
        tokens.account_id.capacity(),
        tokens.plan_type.as_ref().map(String::capacity),
    );
    let retained = crate::connections::ingress_plan("subscription token result", retained)?;
    Ok(storage.split_admitted(retained)?.initialize(|| tokens))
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
