//! Candidate storage is separate from the engine's authority and CAS decisions.

use layer3_adapter::ingress_budget::{
    AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};

use super::{CacheUpdate, Duration, SecretValue, SubscriptionRecord, SystemTime};
use crate::connections::subscription_store::{overflow_subscription_revision, RefreshLease};

pub(super) type RecordChange<'a> = crate::rules::RecordChange<'a, SecretValue, Duration>;

impl RecordChange<'_> {
    // formal: blocked — The verified record transition receives the derived clone of the typed source. SystemTime supplies the lease deadline, and out-of-range custom revisions retain the existing Rust overflow policy. | claim_preserves_authority_cache_and_login_and_starts_the_requested_lease
    pub(super) fn build(self, source: &SubscriptionRecord) -> SubscriptionRecord {
        crate::rules::build_refresh_record(
            source.clone(),
            self,
            overflow_subscription_revision,
            |holder, lease_lifetime| RefreshLease {
                holder: holder.to_owned(),
                expires_at: SystemTime::now() + lease_lifetime,
            },
            SecretValue::clone,
        )
    }

    // formal: blocked — AllocationPlan::requested_bytes and SecretValue::expose supply lengths. The verified peak selects the charge from the actual record change. | completion_keeps_clears_or_replaces_cache_without_changing_other_authority
    fn plan(&self, source: &SubscriptionRecord) -> Result<AllocationPlan, AdmissionRefusal> {
        // Build clones the whole old record before replacing a lease or cache.
        // Keep that complete copy allowance while its replacement is allocated;
        // this includes both backing owners, whose allocation follows build.
        let replacement =
            crate::rules::refresh_replacement_bytes(self, |cache| cache.expose().len());
        crate::connections::ingress_plan(
            "subscription refresh candidate",
            crate::rules::refresh_candidate_bytes(
                source.copy_plan()?.requested_bytes(),
                replacement,
            ),
        )
    }
}

impl SubscriptionRecord {
    /// The caller owns unique holder generation; this admits only its new copy
    /// and candidate record. A candidate cannot authorize its own CAS write.
    // formal: blocked — SharedOwned observes exact record and holder domains and retains the admitted candidate. admitted_refresh_claim checks both before the proved RecordChange plan or construction. | record_holder_and_replacement_cache_require_the_same_root_and_attachment
    pub(in crate::connections) fn claim_admitted(
        source: &SharedOwned<Self>,
        holder: &SharedOwned<String>,
        lease_lifetime: Duration,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<Self>, AdmissionRefusal> {
        require_local(crate::rules::admitted_refresh_claim(
            source.shares_custody_domain(policy),
            holder.shares_custody_domain(policy),
        ))?;
        RecordChange::Claim {
            holder,
            lease_lifetime,
        }
        .initialize(source, policy)
    }

    /// The shared engine selects cache replacement, clearing or preservation
    /// only after its existing incarnation and holder checks.
    // formal: blocked — SharedOwned opens the retained source and replacement after their exact domain checks. project_cache_update preserves Replace, Clear or Keep before the proved candidate transition. | completion_keeps_clears_or_replaces_cache_without_changing_other_authority
    pub(in crate::connections) fn finish_admitted(
        source: &SharedOwned<Self>,
        cache: CacheUpdate<'_, SharedOwned<SecretValue>>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<Self>, AdmissionRefusal> {
        require_local(source.shares_custody_domain(policy))?;
        let cache = crate::rules::project_cache_update(cache, |cache| {
            require_local(cache.shares_custody_domain(policy))?;
            Ok::<_, AdmissionRefusal>(&**cache)
        })?;
        RecordChange::Finish(cache).initialize(source, policy)
    }
}

impl RecordChange<'_> {
    fn initialize(
        self,
        source: &SubscriptionRecord,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<SubscriptionRecord>, AdmissionRefusal> {
        let storage = policy.admit(IngressClass::Data, self.plan(source)?)?;
        Ok(storage.initialize(|| self.build(source)))
    }
}

// formal: core — Refuse when the adapter domain observation does not match. | rules::owned_payload
fn require_local(local: bool) -> Result<(), AdmissionRefusal> {
    crate::rules::owned_payload(local, ()).ok_or(AdmissionRefusal::InvalidPlan {
        phase: "subscription refresh candidate ownership",
    })
}

#[cfg(test)]
#[path = "subscriptions_refresh_records_tests.rs"]
mod tests;
