//! New copies retain their own admission; original reads need a source owner.

use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};

use super::SubscriptionRecord;
use crate::connections::ingress_plan;
use crate::rules::{record_copy_bytes, subscription_cache_copy_bytes, RecordCopySizes};
use cma_auth::SecretValue;

impl SubscriptionRecord {
    /// This admits only the new snapshot, never a preceding legacy store read.
    // formal: blocked — SharedOwned exposes the source domain and initializes the record clone. owned_payload and record_copy_bytes gate same-domain admission at the record's peak. | admitted_record_copy_preserves_every_optional_field_and_authority
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "admitted subscription refresh integration")
    )]
    pub(in crate::connections) fn copy_admitted(
        source: &SharedOwned<Self>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<Self>, AdmissionRefusal> {
        require_owner(source, policy)?;
        let storage = policy.admit(IngressClass::Data, source.copy_plan()?)?;
        Ok(storage.initialize(|| (**source).clone()))
    }

    /// The decoder receives a separately retained secret without extracting or
    /// prematurely releasing the record's cache. SecretValue keeps zeroization.
    // formal: blocked — SharedOwned initializes an independently budgeted SecretValue. owned_payload and subscription_cache_copy_bytes verify the domain and exact present-cache charge. | foreign_root_and_sibling_attachment_refuse_even_an_absent_cache
    pub(in crate::connections) fn cache_admitted(
        source: &SharedOwned<Self>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<Option<SharedOwned<SecretValue>>, AdmissionRefusal> {
        require_owner(source, policy)?;
        source
            .cache
            .as_ref()
            .map(|cache| {
                let storage = policy.admit(
                    IngressClass::Data,
                    ingress_plan(
                        "subscription cache copy",
                        subscription_cache_copy_bytes(
                            sizing::shared_owner_bytes::<SecretValue>(),
                            cache.expose().len(),
                        ),
                    )?,
                )?;
                Ok(storage.initialize(|| cache.clone()))
            })
            .transpose()
    }
}

// formal: core — Accept the adapter root and attachment observation only when both match. | rules::owned_payload
fn require_owner(
    source: &SharedOwned<SubscriptionRecord>,
    policy: &IngressOwnershipPolicy,
) -> Result<(), AdmissionRefusal> {
    crate::rules::owned_payload(source.shares_custody_domain(policy), ()).ok_or(
        AdmissionRefusal::InvalidPlan {
            phase: "subscription record ownership",
        },
    )
}

impl SubscriptionRecord {
    // formal: blocked — String and secret lengths supply the verified peak; AllocationPlan owns the adapter representation. | admitted_record_copy_preserves_every_optional_field_and_authority
    pub(in crate::connections) fn copy_plan(&self) -> Result<AllocationPlan, AdmissionRefusal> {
        // All dynamic fields are String (including SubjectId and SecretValue).
        // String::clone copies len bytes, not the original spare capacity. Options,
        // timestamps and the handoff state are inline in the shared payload layout.
        let pending = self.pending.as_ref();
        ingress_plan(
            "subscription record copy",
            record_copy_bytes(&RecordCopySizes {
                shared_owner: sizing::shared_owner_bytes::<SubscriptionRecord>(),
                owner: self.owner.as_str().len(),
                incarnation: self.incarnation.len(),
                cache: self.cache.as_ref().map_or(0, |cache| cache.expose().len()),
                intent: pending.map_or(0, |pending| pending.intent.len()),
                login_id: pending.map_or(0, |pending| pending.device.login_id.len()),
                verification_url: pending
                    .map_or(0, |pending| pending.device.verification_url.len()),
                user_code: pending.map_or(0, |pending| pending.device.user_code.len()),
                worker: pending.map_or(0, |pending| pending.worker.len()),
                holder: self
                    .refresh_lease
                    .as_ref()
                    .map_or(0, |lease| lease.holder.len()),
            }),
        )
    }
}

#[cfg(test)]
#[path = "subscription_store_ingress_tests.rs"]
mod tests;
