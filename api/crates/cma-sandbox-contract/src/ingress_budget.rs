//! Shared admission for accounted ingress owners; this is not an RSS bound.

use std::sync::{atomic::AtomicBool, Arc, OnceLock};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const PROCESS_BYTES: usize = 128 * 1024 * 1024;

mod attachment;
pub mod admission_rules;
pub mod admitted_error;
mod classes;
pub type SharedComponentOwned<T> =
    component::SharedComponentOwned<T, IngressReservation>;

use scope_future::map_owned;

pub mod component;
pub mod custody;
pub mod custody_rules;
pub mod diagnostic_text;
pub mod scope_future;
pub mod diagnostic;
pub mod failure;
pub mod observation;
pub mod operation;
pub mod ownership;
pub mod root_storage;
pub mod scope;
pub mod sizing;
pub mod sizing_rules;
pub mod watch;
pub mod watch_layout;

pub use crate::conversation_channel::admitted::{
    AdmittedConversationChannel, AdmittedConversationInputReceiver,
    AdmittedConversationInputSender, AdmittedConversationSendOutcome,
    AdmittedConversationSettingsSupport,
};
pub use attachment::IngressAttachment;
pub use failure::{AdmissionRefusal, AdmittedError};
pub use observation::DeliveryObservation;
pub use operation::AdmittedOperation;
pub use ownership::{AdmittedFrame, AdmittedSocket, ReservationBundle, SharedOwned};
pub use scope::{IngressWorkScope, OwnedWork};
pub use sizing::{AllocationPlan, ClassBounds, IngressClass};
pub use watch::{AdmittedWatchReceiver, AdmittedWatchSender};

/// One allocation authority shared by adapter and durable-consumer components.
/// Owners still enforce their independent component limits.
#[derive(Clone)]
pub struct IngressBudget(
    Arc<Semaphore>,
    Arc<BudgetPolicy>,
    Option<Arc<Semaphore>>,
    Option<custody::SharedCustody<attachment::AttachmentStorage>>,
);

struct BudgetPolicy {
    capacity: usize,
    classes: OnceLock<ClassPools>,
    initializing_classes: AtomicBool,
    bootstrap: root_storage::Bootstrap,
}

use classes::ClassPools;

/// Explicit runtime-only policy. Constructing this does not enable any caller.
#[derive(Clone)]
pub struct IngressOwnershipPolicy {
    root: IngressBudget,
    bounds: ClassBounds,
}

impl IngressOwnershipPolicy {
    pub fn new(root: IngressBudget, bounds: ClassBounds) -> crate::Result<Self> {
        Self::new_admitted(root, bounds).map_err(Into::into)
    }

    /// Construct the opt-in policy with fixed, allocation-free refusals.
    // formal: core — Apply the exact root gate before installing any class pools. | ingress_budget::admission_rules::policy_root_admitted
    pub fn new_admitted(
        root: IngressBudget,
        bounds: ClassBounds,
    ) -> Result<Self, AdmissionRefusal> {
        if !admission_rules::policy_root_admitted(
            root.2.is_some(), root.3.is_some(), bounds.total_bytes(), root.1.capacity,
        ) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "class policy root",
            });
        }
        classes::install(&root, bounds)?;
        Ok(Self { root, bounds })
    }

    pub fn bounds(&self) -> ClassBounds {
        self.bounds
    }

    /// Budget identity only; a shared root does not confer effect authority.
    // formal: core — Compare the original live root semaphore allocations. | std::sync::Arc | Observe the data address of each original root before comparing. | ingress_budget::custody::same_custody_address
    pub fn shares_root(&self, other: &Self) -> bool {
        custody::same_custody_address(
            Arc::as_ptr(&self.root.0).addr(),
            Arc::as_ptr(&other.root.0).addr(),
        )
    }

    /// Existing component pools receive this handle without changing their caps.
    pub fn budget(&self, class: IngressClass) -> IngressBudget {
        let classes = self.root.1.classes.get().expect("policy installs classes");
        let ceiling = match class {
            IngressClass::Data => &classes.data,
            IngressClass::Transformation => &classes.transformation,
            IngressClass::Control => &classes.control,
        };
        IngressBudget(
            self.root.0.clone(),
            self.root.1.clone(),
            Some(ceiling.clone()),
            self.root.3.clone(),
        )
    }

    pub fn reserve(
        &self,
        class: IngressClass,
        plan: AllocationPlan,
    ) -> crate::Result<ReservationBundle> {
        ReservationBundle::try_acquire(&self.budget(class), plan)
    }

    pub fn admit(
        &self,
        class: IngressClass,
        plan: AllocationPlan,
    ) -> Result<ReservationBundle, AdmissionRefusal> {
        ReservationBundle::try_admit(&self.budget(class), plan)
    }
}

impl IngressBudget {
    pub fn process() -> Self {
        static POOL: OnceLock<IngressBudget> = OnceLock::new();
        POOL.get_or_init(|| Self::new(PROCESS_BYTES)).clone()
    }

    pub fn new(bytes: usize) -> Self {
        let bootstrap = root_storage::bootstrap();
        Self(
            Arc::new(Semaphore::new(bytes)),
            Arc::new(BudgetPolicy {
                capacity: bytes,
                classes: OnceLock::new(),
                initializing_classes: AtomicBool::new(false),
                bootstrap,
            }),
            None,
            None,
        )
    }

    // formal: core — Expose only the bytes available in both the root and present class. | Tokio semaphore observations | Read the original root count before the optional original class count. | ingress_budget::sizing_rules::available_capacity
    pub fn available_bytes(&self) -> usize {
        sizing_rules::available_capacity(
            self.0.available_permits(),
            self.2.as_ref().map(|pool| pool.available_permits()),
        )
    }

    pub fn capacity_bytes(&self) -> usize {
        self.1.capacity
    }

    /// Fixed construction allowance before opt-in; included in metadata_bytes
    /// after policy installation. The process constructor installs one root.
    pub fn bootstrap_bytes(&self) -> usize {
        self.1.bootstrap.bytes()
    }

    /// Resident root, class and process storage stays charged while retained.
    pub fn metadata_bytes(&self) -> usize {
        self.1
            .classes
            .get()
            .map_or(0, |classes| classes.bounds.metadata_bytes())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn reserved_work_bytes(&self) -> usize {
        assert!(self.2.is_none(), "inspect the process root");
        self.capacity_bytes() - self.metadata_bytes() - self.available_bytes()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn assert_idle(&self) {
        assert!(self.2.is_none(), "inspect the process root");
        assert_eq!(
            self.available_bytes() + self.metadata_bytes(),
            self.capacity_bytes(),
            "only resident metadata may remain charged"
        );
    }

    // formal: core — Admit only the original representable permit count before touching either pool. | Tokio semaphore permits | Keep class acquisition before root acquisition so an unsuccessful root releases the class. | ingress_budget::sizing_rules::permit_count
    fn try_reserve(&self, bytes: usize) -> Option<AggregateReservation> {
        let bytes = sizing_rules::permit_count(bytes)?;
        let class = match &self.2 {
            Some(pool) => Some(pool.clone().try_acquire_many_owned(bytes).ok()?),
            None => None,
        };
        let root = self.0.clone().try_acquire_many_owned(bytes).ok()?;
        Some(AggregateReservation {
            root,
            class,
            attachment: self.3.clone(),
            policy: self.1.clone(),
        })
    }
}

impl Drop for IngressBudget {
    fn drop(&mut self) {
        // The policy owns the class-pool allowance. Release this handle's
        // semaphore before dropping that policy, including on a final handle.
        drop(self.2.take());
        drop(self.3.take());
    }
}

struct AggregateReservation {
    root: OwnedSemaphorePermit,
    class: Option<OwnedSemaphorePermit>,
    attachment: Option<custody::SharedCustody<attachment::AttachmentStorage>>,
    // Keep class pools through permit release and their final physical drop.
    policy: Arc<BudgetPolicy>,
}

impl AggregateReservation {
    // formal: core — Split only as many permits as the root reservation holds. | Tokio semaphore permits | Check the original root count before splitting the root and then the class. | ingress_budget::sizing_rules::split_fits
    fn split(&mut self, bytes: usize) -> Option<Self> {
        if !sizing_rules::split_fits(self.root.num_permits(), bytes) {
            return None;
        }
        Some(Self {
            root: self.root.split(bytes)?,
            class: self.class.as_mut().map(|class| {
                class
                    .split(bytes)
                    .expect("class and root reservations match")
            }),
            attachment: self.attachment.clone(),
            policy: self.policy.clone(),
        })
    }
}

/// Inseparable component and aggregate reservations. Place this after the owned
/// allocation so that storage is freed before either allowance is returned.
pub struct IngressReservation {
    _component: OwnedSemaphorePermit,
    _aggregate: Option<AggregateReservation>,
}

impl IngressReservation {
    /// Transfer an acquired reservation without releasing or reacquiring permits.
    /// The caller must include sizing::component_shared_owner_bytes::<T>(),
    /// dynamic payload capacities and simultaneous initialization scratch in the
    /// original reservation. Partial initialization unwinds before that owner.
    // formal: no decision — Forward the acquired reservation and original initializer.
    pub fn initialize_shared<T>(self, initialize: impl FnOnce() -> T) -> SharedComponentOwned<T> {
        SharedComponentOwned::initialize(self, initialize)
    }

    /// Never waits while holding another reservation. Any failed acquisition
    /// rolls back the partial component reservation before returning refusal.
    // formal: core — Convert the original permit count before acquiring either reservation. | Tokio semaphore permits | Keep component acquisition before the optional aggregate and release the component if aggregate acquisition refuses. | ingress_budget::sizing_rules::permit_count
    pub fn try_acquire(
        component: &Arc<Semaphore>,
        aggregate: Option<&IngressBudget>,
        bytes: usize,
    ) -> Option<Self> {
        let bytes = sizing_rules::permit_count(bytes)?;
        let component = component.clone().try_acquire_many_owned(bytes).ok()?;
        let aggregate = match aggregate {
            Some(pool) => Some(pool.try_reserve(bytes as usize)?),
            None => None,
        };
        Some(Self {
            _component: component,
            _aggregate: aggregate,
        })
    }
}

#[cfg(test)]
#[path = "ingress_budget_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ingress_budget/executor_storage_tests.rs"]
mod executor_storage_tests;

#[cfg(test)]
#[path = "ingress_budget/root_storage_tests.rs"]
mod root_storage_tests;
