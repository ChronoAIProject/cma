//! Single-use custody of the exact prepared and suspended native member observations.
use cma_runtime_wire::runtime::RuntimeHandle;
use kube::api::DynamicObject;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use super::suspend_handoff_policy::{handoff_cache_should_prune, handoff_is_fresh};

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PreparedKey {
    pub runtime: RuntimeHandle,
    pub request_sha256: String,
    pub home_identity: String,
    pub resource_version: String,
    pub operation_id: String,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SuspendedKey {
    pub runtime: RuntimeHandle,
    pub request_sha256: String,
    pub home_identity: String,
}

struct HandoffObjects {
    desired: DynamicObject,
    observed: DynamicObject,
    cached_at: Instant,
}

/// Short-lived, single-use handoff of freshly proved native-home Sandbox
/// authority across the sequential `prepare -> suspend -> verify_suspended`
/// phases of a single Pause. Every mutation still enforces Kubernetes
/// `(uid, resourceVersion)` CAS, and any cache miss, expiration, or 409
/// conflict falls back to a full live `prove_native_home` read.
#[derive(Default)]
pub struct SuspendHandoff {
    prepared: Mutex<HashMap<PreparedKey, HandoffObjects>>,
    suspended: Mutex<HashMap<SuspendedKey, HandoffObjects>>,
}

impl SuspendHandoff {
    // formal: blocked — Expire both handoffs for the original runtime. | Mutex and HashMap | Remove only keys for the supplied runtime. | native_suspend_handoff::invalidate_clears_only_the_original_runtime
    pub fn invalidate(&self, runtime: &RuntimeHandle) {
        self.prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|key, _| &key.runtime != runtime);
        self.suspended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|key, _| &key.runtime != runtime);
    }

    // formal: blocked — Cache the single admitted preparation and its original observed objects. | Mutex, HashMap, Kubernetes and monotonic clock | Preserve the original key and prune expired entries only at the checked threshold. | native_suspend_handoff::prepared_and_suspended_handoffs_use_exact_keys_once
    pub fn store_prepared(&self, key: PreparedKey, desired: DynamicObject, actual: DynamicObject) {
        let now = Instant::now();
        let mut guard = self
            .prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if handoff_cache_should_prune(guard.len()) {
            guard.retain(|_, entry| {
                handoff_is_fresh(now.duration_since(entry.cached_at).as_nanos())
            });
        }
        guard.insert(
            key,
            HandoffObjects {
                desired,
                observed: actual,
                cached_at: now,
            },
        );
    }

    // formal: blocked — Consume the single admitted preparation and return fresh evidence. | Mutex, HashMap, Kubernetes and monotonic clock | Remove the exact key before its time check. | native_suspend_handoff::prepared_and_suspended_handoffs_use_exact_keys_once
    pub fn take_prepared(&self, key: &PreparedKey) -> Option<(DynamicObject, DynamicObject)> {
        let entry = self
            .prepared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key)?;
        handoff_is_fresh(entry.cached_at.elapsed().as_nanos())
            .then_some((entry.desired, entry.observed))
    }

    // formal: blocked — Cache the observed suspension for exact one-use verification. | Mutex, HashMap, Kubernetes and monotonic clock | Keep the original key and check the same pruning threshold. | native_suspend_handoff::prepared_and_suspended_handoffs_use_exact_keys_once
    pub fn store_suspended(
        &self,
        key: SuspendedKey,
        desired: DynamicObject,
        updated: DynamicObject,
    ) {
        let now = Instant::now();
        let mut guard = self
            .suspended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if handoff_cache_should_prune(guard.len()) {
            guard.retain(|_, entry| {
                handoff_is_fresh(now.duration_since(entry.cached_at).as_nanos())
            });
        }
        guard.insert(
            key,
            HandoffObjects {
                desired,
                observed: updated,
                cached_at: now,
            },
        );
    }

    // formal: blocked — Consume the exact observed suspension and return fresh evidence. | Mutex, HashMap, Kubernetes and monotonic clock | Remove the exact key before its time check. | native_suspend_handoff::prepared_and_suspended_handoffs_use_exact_keys_once
    pub fn take_suspended(&self, key: &SuspendedKey) -> Option<(DynamicObject, DynamicObject)> {
        let entry = self
            .suspended
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key)?;
        handoff_is_fresh(entry.cached_at.elapsed().as_nanos())
            .then_some((entry.desired, entry.observed))
    }
}
