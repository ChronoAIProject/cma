//! Fixed-value watches whose backing storage follows every sender and receiver.

use std::sync::RwLock;
use tokio::sync::{watch, Notify};

use super::watch_layout::{watch_backing_bytes, WatchLayout};
use super::{
    AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, IngressWorkScope,
    ReservationBundle,
};

#[cfg(target_vendor = "apple")]
const WATCH_LOCK_BACKING_BYTES: usize = 9 * size_of::<libc::pthread_mutex_t>();
#[cfg(not(target_vendor = "apple"))]
const WATCH_LOCK_BACKING_BYTES: usize = 0;

#[derive(Debug)]
pub struct AdmittedWatchSender<T: Copy> {
    sender: watch::Sender<T>,
    storage: IngressWorkScope,
}

#[derive(Debug)]
pub struct AdmittedWatchReceiver<T: Copy> {
    receiver: watch::Receiver<T>,
    storage: IngressWorkScope,
}

impl<T: Copy> AdmittedWatchSender<T> {
    // formal: core — Charge the original Tokio watch and reservation layouts before allocating. | Tokio and platform layouts | Pass the actual size and alignment values through the proved total. | ingress_budget::watch_layout::watch_backing_bytes
    pub fn allocation_plan() -> Result<AllocationPlan, AdmissionRefusal> {
        // Tokio 1.53.3 Shared<T> includes eight receiver Notifies and one sender
        // Notify. Apple Notify mutexes lazily box pthread_mutex_t; Linux is inline.
        let bytes = watch_backing_bytes(
            cfg!(any(target_os = "linux", target_vendor = "apple")),
            WatchLayout {
                value_size: size_of::<RwLock<T>>(),
                value_align: align_of::<RwLock<T>>(),
                notify_size: size_of::<Notify>(),
                notify_align: align_of::<Notify>(),
                word_size: size_of::<usize>(),
                word_align: align_of::<usize>(),
                lock_backing: WATCH_LOCK_BACKING_BYTES,
                reservation_size: size_of::<ReservationBundle>(),
                reservation_align: align_of::<ReservationBundle>(),
            },
        )?;
        AllocationPlan::checked("watch backing storage", &[bytes])
    }

    pub fn channel(
        policy: &IngressOwnershipPolicy,
        class: IngressClass,
        initial: T,
    ) -> Result<(Self, AdmittedWatchReceiver<T>), AdmissionRefusal> {
        let storage = IngressWorkScope::new(policy.admit(class, Self::allocation_plan()?)?);
        let (sender, receiver) = watch::channel(initial);
        sender.send_replace(initial);
        drop(receiver);
        // A fresh subscription observes the initialized version as already seen.
        let receiver = sender.subscribe();
        Ok((
            Self {
                sender,
                storage: storage.clone(),
            },
            AdmittedWatchReceiver { receiver, storage },
        ))
    }

    pub fn subscribe(&self) -> AdmittedWatchReceiver<T> {
        AdmittedWatchReceiver {
            receiver: self.sender.subscribe(),
            storage: self.storage.clone(),
        }
    }

    pub fn latest(&self) -> T {
        *self.sender.borrow()
    }

    pub fn send_replace(&self, value: T) -> T {
        self.sender.send_replace(value)
    }

    pub fn send_if_modified(&self, update: impl FnOnce(&mut T) -> bool) -> bool {
        self.sender.send_if_modified(update)
    }

    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    pub async fn closed(&self) {
        self.sender.closed().await;
    }

    pub fn requested_bytes(&self) -> usize {
        self.storage.requested_bytes()
    }
}

impl<T: Copy> Clone for AdmittedWatchSender<T> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            storage: self.storage.clone(),
        }
    }
}

impl<T: Copy> AdmittedWatchReceiver<T> {
    pub fn belongs_to(&self, policy: &IngressOwnershipPolicy) -> bool {
        self.storage.belongs_to(policy)
    }

    pub fn observe_current(&self) -> Self {
        let mut receiver = self.clone();
        receiver.take_latest();
        receiver
    }

    pub fn latest(&self) -> T {
        *self.receiver.borrow()
    }

    pub fn take_latest(&mut self) -> T {
        *self.receiver.borrow_and_update()
    }

    pub fn has_changed(&self) -> Result<bool, watch::error::RecvError> {
        self.receiver.has_changed()
    }

    pub async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
        self.receiver.changed().await
    }

    pub fn requested_bytes(&self) -> usize {
        self.storage.requested_bytes()
    }
}

impl<T: Copy> Clone for AdmittedWatchReceiver<T> {
    fn clone(&self) -> Self {
        Self {
            receiver: self.receiver.clone(),
            storage: self.storage.clone(),
        }
    }
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
