use super::acp_watch::{self, ProgressAdmission};
use cma_sandbox_contract::ingress_budget::{
    observation::DeliveryWatchReceiver, AdmissionRefusal, AdmittedWatchSender, IngressClass,
    IngressOwnershipPolicy,
};
use tokio::sync::watch;

#[repr(transparent)]
#[derive(Clone)]
pub struct WatchOwner<T: Copy>(AdmittedWatchSender<T>);

pub type ProgressSender<T> = acp_watch::ProgressSender<T, WatchOwner<T>>;

impl<T: Copy> ProgressAdmission<T> for WatchOwner<T> {
    type Policy = IngressOwnershipPolicy;
    type Receiver = DeliveryWatchReceiver<T>;
    type Error = AdmissionRefusal;

    // formal: blocked — Allocate the original watch at the original data class. | Tokio and ingress budget | Call the same typed owner and preserve its error and receipt. | hosted::acp_watch_binding::tests::actual_watch_keeps_admission_through_last_observer
    fn reserve_progress(initial: T, policy: &Self::Policy) -> Result<Self, Self::Error> {
        AdmittedWatchSender::channel(policy, IngressClass::Data, initial)
            .map(|(sender, _)| Self(sender))
    }

    // formal: no decision — Forward the same update to the original admitted watch.
    fn replace(&self, value: T) {
        self.0.send_replace(value);
    }

    // formal: no decision — Forward the original callback without pre-evaluating it.
    fn modify(&self, update: impl FnOnce(&mut T) -> bool) {
        self.0.send_if_modified(update);
    }

    // formal: no decision — Preserve the original observer and its held admission.
    fn subscribe(&self) -> Self::Receiver {
        DeliveryWatchReceiver::Admitted(self.0.subscribe())
    }

    // formal: no decision — Wrap the exact uncharged observer in the existing variant.
    fn legacy(receiver: watch::Receiver<T>) -> Self::Receiver {
        DeliveryWatchReceiver::Legacy(receiver)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_contract::ingress_budget::{AllocationPlan, ClassBounds, IngressBudget};

    #[test]
    fn actual_watch_keeps_admission_through_last_observer() {
        let root = IngressBudget::new(1024 * 1024);
        let floor = AllocationPlan::checked("watch fixture floor", &[64 * 1024]).unwrap();
        let policy = IngressOwnershipPolicy::new(
            root.clone(),
            ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap(),
        )
        .unwrap();
        let legacy = ProgressSender::new(7u64, None).unwrap();
        let legacy_observer = legacy.observe();
        assert!(matches!(legacy_observer, DeliveryWatchReceiver::Legacy(_)));
        legacy.send_replace(8);
        assert_eq!(legacy_observer.latest(), 8);
        root.assert_idle();
        let admitted = ProgressSender::new(11u64, Some(&policy)).unwrap();
        let actual = admitted.observe();
        assert!(matches!(actual, DeliveryWatchReceiver::Admitted(_)));
        assert!(admitted.legacy_receiver().is_none());
        let held = root.reserved_work_bytes();
        assert!(held > 0);
        admitted.send_if_modified(|value| {
            *value += 1;
            true
        });
        assert_eq!(actual.latest(), 12);
        drop(admitted);
        assert_eq!(root.reserved_work_bytes(), held);
        drop(actual);
        root.assert_idle();
    }
}
