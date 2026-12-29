//! Candidate storage is separate from the engine's authority and CAS decisions.

use layer3_adapter::ingress_budget::{
    AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};

use super::{CacheUpdate, Duration, SecretValue, SubscriptionRecord, SystemTime};
use crate::connections::subscription_store::{next_revision, RefreshLease};

pub(super) enum RecordChange<'a> {
    Claim {
        holder: &'a str,
        lease_lifetime: Duration,
    },
    Finish(CacheUpdate<'a, SecretValue>),
}

impl RecordChange<'_> {
    pub(super) fn build(self, source: &SubscriptionRecord) -> SubscriptionRecord {
        let mut next = source.clone();
        next.revision = next_revision(next.revision);
        match self {
            Self::Claim {
                holder,
                lease_lifetime,
            } => {
                next.refresh_lease = Some(RefreshLease {
                    holder: holder.to_owned(),
                    expires_at: SystemTime::now() + lease_lifetime,
                });
            }
            Self::Finish(cache) => {
                next.refresh_lease = None;
                next.cache =
                    crate::rules::apply_refresh_cache(next.cache, cache, SecretValue::clone);
            }
        }
        next
    }

    // formal: blocked — AllocationPlan::requested_bytes and SecretValue::expose supply the source copy and optional replacement lengths to the checked candidate total. | completion_keeps_clears_or_replaces_cache_without_changing_other_authority
    fn plan(&self, source: &SubscriptionRecord) -> Result<AllocationPlan, AdmissionRefusal> {
        // Build clones the whole old record before replacing a lease or cache.
        // Keep that complete copy allowance while its replacement is allocated;
        // this includes both backing owners, whose allocation follows build.
        let replacement = match self {
            Self::Claim { holder, .. } => Some(holder.len()),
            Self::Finish(CacheUpdate::Replace(cache)) => Some(cache.expose().len()),
            Self::Finish(CacheUpdate::Clear | CacheUpdate::Keep) => None,
        };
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
    pub(in crate::connections) fn finish_admitted(
        source: &SharedOwned<Self>,
        cache: CacheUpdate<'_, SharedOwned<SecretValue>>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<SharedOwned<Self>, AdmissionRefusal> {
        require_local(source.shares_custody_domain(policy))?;
        let cache = match cache {
            CacheUpdate::Replace(cache) => {
                require_local(cache.shares_custody_domain(policy))?;
                CacheUpdate::Replace(&**cache)
            }
            CacheUpdate::Clear => CacheUpdate::Clear,
            CacheUpdate::Keep => CacheUpdate::Keep,
        };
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

fn require_local(local: bool) -> Result<(), AdmissionRefusal> {
    crate::rules::owned_payload(local, ()).ok_or(AdmissionRefusal::InvalidPlan {
        phase: "subscription refresh candidate ownership",
    })
}

#[cfg(test)]
#[path = "subscriptions_refresh_records_tests.rs"]
mod tests;
