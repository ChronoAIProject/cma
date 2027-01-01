//! Capture only authority already held by this process.

use super::{
    super::{transport::QualificationRevoke, MaintenancePolicy},
    Authority, OwnershipCoordinator, OwnershipToken,
};
use crate::agent_ownership::coordination::qualification::{
    agent_digest, ReceiverRevokeQualification,
};
use crate::agent_ownership::local_custody_rules::{
    cancellation_ended_a_live_receiver, captured_owner_holds, captured_receivers_are_readable,
    digest_owner_may_be_captured, digests_name_owner, fault_may_be_armed, owner_may_be_captured,
    receiver_is_requested, request_names_owner, sole_registered,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::time::Instant;

/// The original local authority. This handle cannot be retargeted or reused.
pub struct CapturedOwner(Arc<Authority>);

impl CapturedOwner {
    // formal: no decision — Hash the Agent of the captured owner.
    pub fn agent_digest(&self) -> [u8; 32] {
        agent_digest(&self.0.token.agent_id)
    }

    // formal: core — Compare the two allocations and read the validity of the same one. | tokio clock and watch | The validity is read only after a yes; a no is passed forward and the rule decides from every part. | agent_ownership::local_custody_rules::captured_owner_holds
    pub fn matches(&self, authority: &Arc<Authority>) -> bool {
        let same = Arc::ptr_eq(&self.0, authority);
        // Reading the validity records an expiry, so read it only for this owner.
        let current = same && self.0.is_current();
        captured_owner_holds(same, current)
    }

    // formal: core — Cancel the receiver and report whether this ended a live one. | authority watch | The signal rule of the watch chose the outcome. | agent_ownership::local_custody_rules::cancellation_ended_a_live_receiver
    pub fn cancel(self) -> bool {
        let outcome = self.0.cancel_receiver();
        cancellation_ended_a_live_receiver(outcome)
    }

    // formal: core — Read the confirmed and registered receivers under both locks and hash the only one. | agent_ownership::local_custody_rules::sole_registered
    pub fn confirmed_receiver_digest(&self) -> Option<[u8; 32]> {
        let authority = &self.0;
        let contained = authority.policy == MaintenancePolicy::ContainFailures;
        let current = contained && authority.is_current();
        if !captured_receivers_are_readable(contained, current) {
            return None;
        }
        let registered = authority.receivers.lock().unwrap();
        let confirmed = authority.confirmed_receivers.lock().unwrap();
        let known: Vec<_> = confirmed
            .iter()
            .map(|receiver| registered.contains_key(receiver))
            .collect();
        let sole = sole_registered(&known)?;
        let receiver = confirmed.iter().nth(sole)?;
        Some(Sha256::digest(receiver.as_bytes()).into())
    }

    // formal: core — Find the confirmed receiver under both locks and arm the fault under its own lock. | Weak | The count of strong references shows a held fault. | agent_ownership::local_custody_rules::fault_may_be_armed
    pub fn arm_receiver_revoke(
        &self,
        receiver_digest: [u8; 32],
        fault: Arc<dyn ReceiverRevokeQualification>,
    ) -> bool {
        let authority = &self.0;
        let contained = authority.policy == MaintenancePolicy::ContainFailures;
        let current = contained && authority.is_current();
        if !captured_receivers_are_readable(contained, current) {
            return false;
        }
        let registered = authority.receivers.lock().unwrap();
        let confirmed = authority.confirmed_receivers.lock().unwrap();
        let mut requested = None;
        for receiver in confirmed.iter() {
            let digest: [u8; 32] = Sha256::digest(receiver.as_bytes()).into();
            if receiver_is_requested(registered.contains_key(receiver), &digest, &receiver_digest) {
                requested = Some(receiver);
                break;
            }
        }
        let Some(receiver) = requested else {
            return false;
        };
        let mut registration = authority.qualification_revoke.lock().unwrap();
        let current = authority.is_current();
        let held = registration
            .as_ref()
            .is_some_and(|entry| entry.fault.strong_count() > 0);
        if !fault_may_be_armed(current, held) {
            return false;
        }
        let receiver = receiver.clone();
        let fault = Arc::downgrade(&fault);
        *registration = Some(QualificationRevoke { receiver, fault });
        true
    }
}

impl OwnershipCoordinator {
    // formal: core — Read readiness and the slot of the Agent under the map lock and capture its owner. | tokio clock and watch | The validity is read only after a yes; a no is passed forward and the rule decides from every part. | agent_ownership::local_custody_rules::owner_may_be_captured
    pub async fn capture_qualification_owner(
        &self,
        token: &OwnershipToken,
    ) -> Option<CapturedOwner> {
        // The named member is checked first, before any lock or validity is read.
        if token.instance_id != self.instance_id || !self.is_ready() {
            return None;
        }
        let local = self.owned.lock().unwrap();
        let authority = local.get(&token.agent_id)?.authority.as_ref()?;
        let serving = self.is_ready();
        let held = authority.token.identity();
        let same = request_names_owner(&self.instance_id, held, token.identity());
        // Reading the validity records an expiry, so read it only for this owner.
        let current = serving && same && authority.is_current();
        owner_may_be_captured(serving, same, current).then(|| CapturedOwner(Arc::clone(authority)))
    }
}

impl OwnershipCoordinator {
    // formal: core — Read readiness and every slot under the map lock and capture the first owner with both digests. | SHA-256 | Equal digests mean the same Agent and owner token. Each read follows a yes; a no is passed forward and the rule decides from every part. | agent_ownership::local_custody_rules::digest_owner_may_be_captured
    pub async fn capture_qualification_owner_digest(
        &self,
        selected_agent: [u8; 32],
        selected_owner: [u8; 32],
    ) -> Option<CapturedOwner> {
        if !self.is_ready() {
            return None;
        }
        let local = self.owned.lock().unwrap();
        let serving = self.is_ready();
        for slot in local.values() {
            let Some(authority) = slot.authority.as_ref() else {
                continue;
            };
            let own = authority.token.instance_id == self.instance_id;
            // Reading the validity records an expiry, so read it only for an own
            // owner while serving.
            let current = serving && own && authority.is_current();
            let named = current
                && digests_name_owner(
                    &agent_digest(&authority.token.agent_id),
                    &qualification_owner_digest(&authority.token),
                    &selected_agent,
                    &selected_owner,
                );
            if digest_owner_may_be_captured(serving, own, named, current) {
                return Some(CapturedOwner(Arc::clone(authority)));
            }
        }
        None
    }

    // formal: no decision — Set the hook once and report whether it was the first.
    pub fn attach_qualification_renewal(
        &self,
        hook: Arc<dyn crate::agent_ownership::coordination::qualification::RenewalHook>,
    ) -> bool {
        self.qualification_renewal.set(hook).is_ok()
    }
}

/// Encode the current ownership token without exporting any of its raw fields.
// formal: no decision — Hash one fixed label and the token fields in a fixed order.
pub fn qualification_owner_digest(token: &OwnershipToken) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"cma-qualification/owner/v1\0");
    digest.update(agent_digest(&token.agent_id));
    digest.update((token.instance_id.len() as u64).to_be_bytes());
    digest.update(token.instance_id.as_bytes());
    digest.update(token.epoch.to_be_bytes());
    digest.update(token.protocol.to_be_bytes());
    digest.finalize().into()
}

/// Validate the selected result with the coordinator's original token and time basis.
#[derive(Clone, Copy)]
pub struct RenewalWindow {
    pub(super) started: Instant,
    pub(super) now_ms: i64,
}

impl RenewalWindow {
    // formal: core — Accept only a lease of the same token that still runs on the time basis of the call. | tokio clock | One clock sample decides the remaining time. | ownership::same_owner
    pub fn accepts(&self, token: &OwnershipToken, lease: &super::super::OwnershipLease) -> bool {
        super::require_same_token(token, lease).is_ok()
            && super::deadline(self.started, self.now_ms, lease.expires_at_ms).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_ownership::coordination::test_support::MemoryOwnershipStore;
    use cma_types::AgentId;
    use layer3_adapter::owner_protocol::RevokeQualificationFault;
    use layer3_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};

    struct Receiver(&'static str);

    #[async_trait::async_trait]
    impl ReceiverRevocation for Receiver {
        fn identity(&self) -> String {
            self.0.to_owned()
        }

        async fn revoke(&self) -> layer3_adapter::Result<()> {
            Ok(())
        }
    }

    struct Fault(RevokeQualificationFault);

    impl ReceiverRevokeQualification for Fault {
        fn consume(&self) -> Option<RevokeQualificationFault> {
            Some(self.0)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_waiter_reports_only_a_caller_that_left() {
        use crate::agent_ownership::coordination::{
            qualification::RenewalAttempt, OwnershipError, OwnershipLease,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};

        let left = Arc::new(AtomicUsize::new(0));
        let waiter = || {
            let left = left.clone();
            let write = async { Err(OwnershipError::Stale) };
            RenewalAttempt::new(write, move || {
                left.fetch_add(1, Ordering::SeqCst);
            })
            .waiter
        };
        let token = OwnershipToken {
            agent_id: AgentId("agent".into()),
            instance_id: "member".into(),
            epoch: 1,
            protocol: 1,
        };
        let window = RenewalWindow {
            started: Instant::now(),
            now_ms: 0,
        };
        let answer = |epoch| {
            Ok(OwnershipLease {
                token: OwnershipToken {
                    epoch,
                    ..token.clone()
                },
                expires_at_ms: 15_000,
            })
        };
        drop(waiter());
        assert_eq!(left.load(Ordering::SeqCst), 1);

        // An answer that the caller cannot accept is delivered without a report.
        let refused = waiter()
            .deliver(Err(OwnershipError::Stale), window, &token)
            .await;
        assert!(matches!(refused, Err(OwnershipError::Stale)));
        let foreign = waiter().deliver(answer(2), window, &token).await;
        assert_eq!(foreign.unwrap().token.epoch, 2);
        assert_eq!(left.load(Ordering::SeqCst), 1);

        // An acceptable answer is withheld until the caller leaves.
        let withheld = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            waiter().deliver(answer(1), window, &token),
        );
        assert!(withheld.await.is_err());
        assert_eq!(left.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_a_captured_owner_reports_only_a_live_receiver() {
        let store = MemoryOwnershipStore::default();
        let owner = Authority::with_store_policy(
            OwnershipToken {
                agent_id: AgentId("agent".into()),
                instance_id: "fixture-instance".into(),
                epoch: 1,
                protocol: 1,
            },
            Instant::now() + std::time::Duration::from_secs(15),
            store.client(),
            MaintenancePolicy::ContainFailures,
            None,
        );
        assert!(CapturedOwner(owner.clone()).matches(&owner));
        assert!(CapturedOwner(owner.clone()).cancel());
        assert!(!CapturedOwner(owner.clone()).cancel());
        assert!(!CapturedOwner(owner.clone()).matches(&owner));
    }

    #[tokio::test(start_paused = true)]
    async fn revoke_fault_stays_with_the_confirmed_receiver_and_original_authority() {
        let store = MemoryOwnershipStore::default();
        let make_owner = |agent: &str| {
            Authority::with_store_policy(
                OwnershipToken {
                    agent_id: AgentId(agent.into()),
                    instance_id: "fixture-instance".into(),
                    epoch: 1,
                    protocol: 1,
                },
                Instant::now() + std::time::Duration::from_secs(15),
                store.client(),
                MaintenancePolicy::ContainFailures,
                None,
            )
        };
        let old = make_owner("old");
        let next = make_owner("next");
        for owner in [&old, &next] {
            owner
                .register_receiver(Arc::new(Receiver("exact")))
                .unwrap();
            owner
                .register_receiver(Arc::new(Receiver("other")))
                .unwrap();
        }
        let exact_digest = Sha256::digest(b"exact").into();
        let first = Arc::new(Fault(RevokeQualificationFault::Stale));
        let selected = CapturedOwner(old.clone());
        assert_eq!(selected.confirmed_receiver_digest(), None);
        assert!(!selected.arm_receiver_revoke(exact_digest, first.clone()));
        old.receiver_confirmed("exact");
        next.receiver_confirmed("exact");
        assert_eq!(selected.confirmed_receiver_digest(), Some(exact_digest));
        assert!(!selected.arm_receiver_revoke(Sha256::digest(b"other").into(), first.clone()));
        assert!(selected.arm_receiver_revoke(exact_digest, first.clone()));
        old.revoke();
        assert_eq!(old.qualification_revoke_fault("other"), None);
        assert_eq!(
            old.qualification_revoke_fault("exact"),
            Some(RevokeQualificationFault::Stale)
        );
        assert_eq!(next.qualification_revoke_fault("exact"), None);
        drop(first);
        let second = Arc::new(Fault(RevokeQualificationFault::Invalid));
        assert!(CapturedOwner(next.clone()).arm_receiver_revoke(exact_digest, second.clone()));
        assert_eq!(old.qualification_revoke_fault("exact"), None);
        assert_eq!(
            next.qualification_revoke_fault("exact"),
            Some(RevokeQualificationFault::Invalid)
        );
    }
}
