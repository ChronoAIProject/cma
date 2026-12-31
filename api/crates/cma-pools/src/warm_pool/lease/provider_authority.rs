//! The durable authority a leased reconcile must still hold at its first
//! provider mutation.
//!
//! The provider fences a write to a pool it can read, but nothing fences the
//! creation of a pool that is absent: a retirement that removed the objects
//! leaves none to carry its greater fence. So an attempt reads its own target
//! after any hold and refuses early, writing nothing, unless that record still
//! names its lease with time to spare and retirement has not begun. The read
//! only refuses early: the permit admission that follows is the write ordered
//! with retirement (`reconciler::dispatch`).
use crate::custody::{current_fence, decide, remaining_ms, Refusal};
use crate::warm_pool::{PoolOpLease, WarmPoolTarget};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_authority_spec.rs");

/// One read of the durable target before the provider, and what it allows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Authority<R, E, S> {
    /// The read this authority came from.
    pub source: &'static str,
    /// `None` while the attempt may write.
    pub refusal: Option<Refusal>,
    pub record: Option<R>,
    pub error: Option<E>,
    /// The greatest fence the record names, in its history or its current lease.
    pub current_fence: Option<u64>,
    /// How long the record's lease still runs on the attempt's pass clock.
    pub remaining_ms: Option<i64>,
    /// When the read returned.
    pub read_at: S,
}

impl<R, E, S> Authority<R, E, S> {
    /// The read after any hold and before permit admission.
    pub const BEFORE_PROVIDER: &'static str = "store_read_before_provider";
    /// The read after the target refused a permit.
    pub const AFTER_PERMIT_REFUSAL: &'static str = "store_read_after_permit_refusal";

    /// Interpret the completed read using the target and fence on that same row.
    // formal: core — Project the durable read into checked authority facts and retain its payload. | warm_pool::lease::provider_authority::observe_provider_authority
    pub fn read(
        read: Result<Option<R>, E>,
        read_at: S,
        source: &'static str,
        lease: &PoolOpLease,
        now_ms: i64,
        target_and_fence: fn(&R) -> (&WarmPoolTarget, u64),
    ) -> Self {
        let observation = read
            .as_ref()
            .map(|record| record.as_ref().map(target_and_fence));
        let facts = observe_provider_authority(observation, lease, now_ms);
        let (record, error) = split_authority_read(read);
        Self {
            source,
            refusal: facts.refusal,
            record,
            error,
            current_fence: facts.current_fence,
            remaining_ms: facts.remaining_ms,
            read_at,
        }
    }

    /// This authority, refused for `refusal` unless the read already refused.
    // formal: core — Dispatch the exact authority and fallback to the checked refusal selection. | warm_pool::lease::provider_authority::refuse_authority
    pub fn refused(self, refusal: Refusal) -> Self {
        refuse_authority(self, refusal)
    }

    /// The verdict's label: `held`, or the refusal.
    // formal: core — Return the checked custody label for this refusal. | warm_pool::lease::provider_authority::authority_verdict
    pub fn verdict(&self) -> &'static str {
        authority_verdict(self.refusal)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_refusal_rule(authority, refusal, result)))]
pub fn refuse_authority<R, E, S>(
    mut authority: Authority<R, E, S>,
    refusal: Refusal,
) -> Authority<R, E, S> {
    authority.refusal = match authority.refusal {
        Some(prior) => Some(prior),
        None => Some(refusal),
    };
    authority
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_verdict_rule(refusal, result)))]
pub fn authority_verdict(refusal: Option<Refusal>) -> &'static str {
    match refusal {
        None => "held",
        Some(refusal) => refusal.as_str(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AuthorityFacts {
    pub refusal: Option<Refusal>,
    pub current_fence: Option<u64>,
    pub remaining_ms: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures authority_observation_rule(observation, lease, now_ms, result),
))]
pub fn observe_provider_authority<E>(
    observation: Result<Option<(&WarmPoolTarget, u64)>, &E>,
    lease: &PoolOpLease,
    now_ms: i64,
) -> AuthorityFacts {
    match observation {
        Err(_) => AuthorityFacts {
            refusal: Some(Refusal::ReadFailed),
            current_fence: None,
            remaining_ms: None,
        },
        Ok(None) => AuthorityFacts {
            refusal: Some(Refusal::TargetAbsent),
            current_fence: None,
            remaining_ms: None,
        },
        Ok(Some((target, last_fence))) => {
            let held = target.op_lease.as_ref();
            let refusal = match decide(Some((target, last_fence)), lease, now_ms) {
                Ok(()) => None,
                Err(reason) => Some(reason),
            };
            let remaining_ms = match held {
                None => None,
                Some(lease) => Some(remaining_ms(lease.lease_until_ms, now_ms)),
            };
            AuthorityFacts {
                refusal,
                current_fence: Some(current_fence(last_fence, held)),
                remaining_ms,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_read_payload_rule(read, result)))]
pub fn split_authority_read<R, E>(read: Result<Option<R>, E>) -> (Option<R>, Option<E>) {
    match read {
        Ok(record) => (record, None),
        Err(error) => (None, Some(error)),
    }
}
