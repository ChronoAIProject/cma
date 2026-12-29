use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::rules::StageIdentity;

type Identity = [u8; 32];

#[derive(Debug, PartialEq, Eq)]
pub enum StageRefusal {
    Duplicate,
    Capacity,
}

struct Held<const CLASSES: usize> {
    callers: BTreeMap<Identity, [bool; CLASSES]>,
    targets: BTreeSet<(Identity, usize)>,
}

/// Admission slots sized for the proposed connection-demand envelope. These
/// bound HTTP concurrency only until stage fan-out/deferred work is qualified.
pub struct StageBudget<const CLASSES: usize> {
    lifecycle: [Arc<Semaphore>; CLASSES],
    held: Mutex<Held<CLASSES>>,
    max_callers: usize,
}

impl<const CLASSES: usize> StageBudget<CLASSES> {
    /// Set an independent concurrency budget for each class and a shared caller limit.
    // formal: no decision — Construct one semaphore per supplied capacity and allocate empty registration state.
    pub fn new(credits: [usize; CLASSES], max_callers: usize) -> Arc<Self> {
        Arc::new(Self {
            lifecycle: credits.map(|credits| Arc::new(Semaphore::new(credits))),
            held: Mutex::new(Held {
                callers: BTreeMap::new(),
                targets: BTreeSet::new(),
            }),
            max_callers,
        })
    }

    // formal: blocked — Acquire a stage with cancellation-safe registration. The demand rule is proved, while lock and semaphore effects remain open. | admission_waiters_and_stage_refusal_order
    pub async fn stage(
        self: &Arc<Self>,
        caller: Identity,
        target: Identity,
        class: usize,
        demand: u32,
    ) -> Result<StagePermit<CLASSES>, StageRefusal> {
        if !crate::rules::valid_stage(class, CLASSES, demand) {
            return Err(StageRefusal::Capacity);
        }
        // Bound the FIFO wait by distinct callers and reject duplicates before
        // they join it. Dropping a waiter releases both identities immediately.
        let registration = self.register(StageIdentity {
            caller,
            target,
            class,
        })?;
        let permit = self.lifecycle[class]
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| StageRefusal::Capacity)?;
        Ok(StagePermit {
            _registration: registration,
            _permit: permit,
        })
    }

    // formal: blocked — Apply duplicate and capacity outcomes atomically. Refusal precedence is proved, while the map invariant remains open. | admission_waiters_and_stage_refusal_order
    fn register(
        self: &Arc<Self>,
        identity: StageIdentity,
    ) -> Result<Registration<CLASSES>, StageRefusal> {
        let mut held = self.held.lock().unwrap();
        let registered = held.callers.get(&identity.caller);
        let identity = match crate::rules::registration(
            identity,
            registered.is_some_and(|classes| classes[identity.class]),
            held.targets.contains(&(identity.target, identity.class)),
            registered.is_some(),
            held.callers.len(),
            self.max_callers,
        ) {
            crate::rules::Registration::Duplicate => return Err(StageRefusal::Duplicate),
            crate::rules::Registration::Capacity => return Err(StageRefusal::Capacity),
            crate::rules::Registration::Accept(identity) => identity,
        };
        held.callers
            .entry(identity.caller)
            .or_insert([false; CLASSES])[identity.class] = true;
        held.targets.insert((identity.target, identity.class));
        Ok(Registration {
            budget: self.clone(),
            identity,
        })
    }

    #[cfg(test)]
    fn try_stage(
        self: &Arc<Self>,
        caller: Identity,
        target: Identity,
        class: usize,
        demand: u32,
    ) -> Result<StagePermit<CLASSES>, StageRefusal> {
        use futures_util::FutureExt;
        self.stage(caller, target, class, demand)
            .now_or_never()
            .ok_or(StageRefusal::Capacity)?
    }
}

/// Keep the permit with its executing future until that future is joined.
/// Dropping only an HTTP observer must not release a still-running stage.
pub struct StagePermit<const CLASSES: usize> {
    _registration: Registration<CLASSES>,
    _permit: OwnedSemaphorePermit,
}

struct Registration<const CLASSES: usize> {
    budget: Arc<StageBudget<CLASSES>>,
    identity: StageIdentity,
}

impl<const CLASSES: usize> Drop for Registration<CLASSES> {
    // formal: blocked — Remove the stage from the held caller and target maps. The map and mutex invariant is open. | admission_waiters_and_stage_refusal_order
    fn drop(&mut self) {
        let mut held = self.budget.held.lock().unwrap();
        let classes = held
            .callers
            .get_mut(&self.identity.caller)
            .expect("stage owns its caller entry");
        let keep_caller = crate::rules::release_stage(classes, self.identity.class);
        if !keep_caller {
            held.callers.remove(&self.identity.caller);
        }
        held.targets
            .remove(&(self.identity.target, self.identity.class));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(name: &str) -> Identity {
        let mut key = [0; 32];
        key[..name.len()].copy_from_slice(name.as_bytes());
        key
    }

    #[test]
    fn stop_reserve_and_each_caller_share_survive_delete_saturation() {
        let budget = StageBudget::new([2, 4], 1024);
        let deletes: Vec<_> = (0..4)
            .map(|i| {
                budget
                    .try_stage(
                        identity(&format!("caller-{i}")),
                        identity(&format!("agent-{i}")),
                        1,
                        1,
                    )
                    .unwrap()
            })
            .collect();
        assert!(matches!(
            budget.try_stage(identity("extra"), identity("extra"), 1, 1),
            Err(StageRefusal::Capacity)
        ));
        assert!(matches!(
            budget.try_stage(identity("caller-0"), identity("another"), 1, 1),
            Err(StageRefusal::Duplicate)
        ));
        let stop = budget
            .try_stage(identity("caller-0"), identity("agent-0"), 0, 1)
            .unwrap();
        let other_stop = budget
            .try_stage(identity("other"), identity("agent-other"), 0, 1)
            .unwrap();
        assert!(matches!(
            budget.try_stage(identity("third"), identity("third"), 0, 1),
            Err(StageRefusal::Capacity)
        ));
        drop((deletes, stop, other_stop));
        assert!(budget.held.lock().unwrap().callers.is_empty());
        assert!(budget.held.lock().unwrap().targets.is_empty());
        assert_eq!(budget.lifecycle[0].available_permits(), 2);
        assert_eq!(budget.lifecycle[1].available_permits(), 4);
    }

    #[test]
    fn target_single_flight_map_capacity_and_stage_weight_fail_closed() {
        let budget = StageBudget::new([2, 4], 1);
        let permit = budget
            .try_stage(identity("caller"), identity("agent"), 0, 1)
            .unwrap();
        assert!(matches!(
            budget.try_stage(identity("other"), identity("agent"), 0, 1),
            Err(StageRefusal::Duplicate)
        ));
        assert!(matches!(
            budget.try_stage(identity("other"), identity("other"), 1, 1),
            Err(StageRefusal::Capacity)
        ));
        assert!(budget
            .try_stage(identity("caller"), identity("other"), 1, 2)
            .is_err());
        assert!(budget
            .try_stage(identity("caller"), identity("other"), 1, 0)
            .is_err());
        drop(permit);
        assert!(budget
            .try_stage(identity("other"), identity("agent"), 0, 1)
            .is_ok());
    }
}
