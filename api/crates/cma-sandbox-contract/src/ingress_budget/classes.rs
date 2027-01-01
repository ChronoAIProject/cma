use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::{
    sizing_rules::{class_pool_capacity, permit_count, resident_bootstrap_capacity},
    AdmissionRefusal, ClassBounds, IngressBudget,
};

pub(super) struct ClassPools {
    pub(super) bounds: ClassBounds,
    pub(super) data: Arc<Semaphore>,
    pub(super) transformation: Arc<Semaphore>,
    pub(super) control: Arc<Semaphore>,
    pub(super) active_attachments: AtomicUsize,
    // All three Arc allocations and their lock backing are freed first. Every
    // class handle/permit retains BudgetPolicy until its own semaphore drop.
    _storage: OwnedSemaphorePermit,
}

// formal: core — Retain the semaphore layout refusal, then charge exactly three class pools. | ingress_budget::sizing_rules::class_pool_capacity
pub(super) fn storage_bytes() -> Result<usize, AdmissionRefusal> {
    let semaphore = super::sizing::semaphore_storage_bytes()?;
    class_pool_capacity(semaphore).ok_or(AdmissionRefusal::InvalidPlan { phase: "class pools" })
}

// formal: core — Keep the exact permanent and returnable shares of the installed allowances. | Tokio semaphore and OnceLock | Acquire all metadata permits first, subtract the actual retained class charge, then install the pools before forgetting the permanent share. | ingress_budget::sizing_rules::resident_bootstrap_capacity
pub(super) fn install(root: &IngressBudget, bounds: ClassBounds) -> Result<(), AdmissionRefusal> {
    if root.1.classes.get().is_none() {
        let _initializing = Initialization::claim(&root.1.initializing_classes)?;
        if root.1.classes.get().is_none() {
            let metadata_permits = permit_count(bounds.metadata_bytes())
                .expect("resident bounds fit the class permit count");
            let mut storage = root
                .0
                .clone()
                .try_acquire_many_owned(metadata_permits)
                .map_err(|_| AdmissionRefusal::AtCapacity {
                    phase: "class pools",
                })?;
            let bootstrap_bytes = resident_bootstrap_capacity(bounds.metadata_bytes(), storage_bytes()?);
            let bootstrap = storage
                .split(bootstrap_bytes)
                .expect("resident bounds include class and process storage");
            let classes = ClassPools {
                bounds,
                data: Arc::new(Semaphore::new(bounds.data_bytes())),
                transformation: Arc::new(Semaphore::new(bounds.transformation_bytes())),
                control: Arc::new(Semaphore::new(bounds.control_bytes())),
                active_attachments: AtomicUsize::new(0),
                _storage: storage,
            };
            assert!(
                root.1.classes.set(classes).is_ok(),
                "exclusive class initialization"
            );
            // Root and process-static bootstrap outlive attachment work. Debit
            // that finite provision once, after successful installation; only
            // the separate class allocations have returnable permits.
            bootstrap.forget();
        }
    }
    if !root
        .1
        .classes
        .get()
        .expect("installed class pools")
        .bounds
        .matches_installed(&bounds)
    {
        return Err(AdmissionRefusal::InvalidPlan {
            phase: "conflicting class bounds",
        });
    }
    Ok(())
}

struct Initialization<'a>(&'a AtomicBool);

impl<'a> Initialization<'a> {
    fn claim(initializing: &'a AtomicBool) -> Result<Self, AdmissionRefusal> {
        // Concurrent temporary pools could consume the protected root floors.
        // Claim the only initializer before reserving or allocating anything.
        initializing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| AdmissionRefusal::AtCapacity {
                phase: "class pool initialization",
            })?;
        Ok(Self(initializing))
    }
}

impl Drop for Initialization<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
#[path = "classes_tests.rs"]
mod tests;
