//! Bounded concurrency for long-running `open_agent_complete` calls.
//!
//! Each `open_agent_complete` occupies a dedicated ephemeral native HTTP
//! session inside `layer3-adapter`'s 16-session physical gate (where 4 slots
//! are reserved for Ownership and 12 are shared by all ordinary runtime work)
//! and boots a Codex runtime inside the target sandbox. Bounding both
//! per-sandbox and per-pod open concurrency keeps ordinary Status/Control and
//! reconciliation headroom free while preventing concurrent agent creates from
//! thrashing a single sandbox pod.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use layer2_core::SandboxId;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Maximum concurrent `open_agent_complete` executions per Agent Manager pod.
///
/// Leaves 8 of the 12 ordinary native HTTP sessions free (and 4 free even when
/// all 4 Ownership reserve slots are simultaneously busy) for sandbox
/// provisioning, reconciliation, workspaces, and control exchanges.
pub(super) const MAX_CONCURRENT_AGENT_OPENS: usize = 4;

/// Maximum concurrent `open_agent_complete` executions targeting the same
/// sandbox so concurrent agent creates do not stampede a single sandbox pod.
pub(super) const MAX_CONCURRENT_AGENT_OPENS_PER_SANDBOX: usize = 2;

pub(super) struct OpenConcurrencyGate {
    pod: Arc<Semaphore>,
    per_sandbox_limit: usize,
    sandboxes: Mutex<HashMap<SandboxId, Weak<Semaphore>>>,
}

/// RAII permits held across an agent open's runtime inspection and
/// `open_agent_complete` exchange.
///
/// Field declaration order guarantees the pod permit is released before the
/// per-sandbox permit on drop.
pub(super) struct OpenConcurrencyPermits {
    _pod: OwnedSemaphorePermit,
    _sandbox: OwnedSemaphorePermit,
}

impl Default for OpenConcurrencyGate {
    fn default() -> Self {
        Self::with_limits(
            MAX_CONCURRENT_AGENT_OPENS,
            MAX_CONCURRENT_AGENT_OPENS_PER_SANDBOX,
        )
    }
}

impl OpenConcurrencyGate {
    pub(super) fn with_limits(pod_limit: usize, per_sandbox_limit: usize) -> Self {
        assert!(pod_limit > 0, "pod open concurrency limit must be positive");
        assert!(
            per_sandbox_limit > 0,
            "per-sandbox open concurrency limit must be positive"
        );
        Self {
            pod: Arc::new(Semaphore::new(pod_limit)),
            per_sandbox_limit,
            sandboxes: Mutex::new(HashMap::new()),
        }
    }

    /// Acquire the per-sandbox permit first and the per-pod permit second.
    ///
    /// Strict `sandbox -> pod` ordering is deadlock-free and work-conserving:
    /// tasks queued behind one busy sandbox never hold pod permits away from
    /// other sandboxes, and dropping a cancelled future releases any already
    /// acquired per-sandbox permit immediately.
    pub(super) async fn acquire(&self, sandbox_id: &SandboxId) -> OpenConcurrencyPermits {
        let sandbox = self.sandbox_semaphore(sandbox_id);
        let sandbox_permit = sandbox
            .acquire_owned()
            .await
            .expect("per-sandbox open concurrency semaphore never closes");
        let pod_permit = Arc::clone(&self.pod)
            .acquire_owned()
            .await
            .expect("per-pod open concurrency semaphore never closes");
        OpenConcurrencyPermits {
            _pod: pod_permit,
            _sandbox: sandbox_permit,
        }
    }

    fn sandbox_semaphore(&self, sandbox_id: &SandboxId) -> Arc<Semaphore> {
        let mut sandboxes = self
            .sandboxes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        sandboxes.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = sandboxes.get(sandbox_id).and_then(Weak::upgrade) {
            return existing;
        }
        let created = Arc::new(Semaphore::new(self.per_sandbox_limit));
        sandboxes.insert(sandbox_id.clone(), Arc::downgrade(&created));
        created
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_limits_preserve_ordinary_native_http_headroom() {
        const OWNERSHIP_RESERVE_FLOOR: usize = 4;
        let gate = OpenConcurrencyGate::default();
        let pod_limit = gate.pod.available_permits();
        let per_sandbox_limit = gate.per_sandbox_limit;
        let ordinary_session_limit =
            layer3_adapter::agent_sandbox::RuntimeCapacityConfig::NATIVE_HTTP_SESSION_LIMIT
                - OWNERSHIP_RESERVE_FLOOR;

        assert_eq!(pod_limit, MAX_CONCURRENT_AGENT_OPENS);
        assert_eq!(per_sandbox_limit, MAX_CONCURRENT_AGENT_OPENS_PER_SANDBOX);
        assert!(per_sandbox_limit >= 1);
        assert!(per_sandbox_limit <= pod_limit);
        // Even if all 4 Ownership reserve slots are simultaneously busy alongside
        // full open concurrency, at least 4 ordinary sessions remain free.
        assert!(ordinary_session_limit.saturating_sub(pod_limit + OWNERSHIP_RESERVE_FLOOR) >= 4);
    }

    #[tokio::test]
    async fn per_sandbox_cap_bounds_concurrent_opens_and_prunes_released_entries() {
        let gate = OpenConcurrencyGate::default();
        let sbx_a = SandboxId("sbx-a".into());
        let sbx_b = SandboxId("sbx-b".into());

        let first = gate.acquire(&sbx_a).await;
        let second = gate.acquire(&sbx_a).await;

        let mut third = Box::pin(gate.acquire(&sbx_a));
        assert!(futures_util::poll!(third.as_mut()).is_pending());

        drop(first);
        let third_permit = third.await;
        drop(second);
        drop(third_permit);

        // Once all permits and waiters for `sbx-a` drop, acquiring another
        // sandbox prunes the expired weak entry from the map.
        let other = gate.acquire(&sbx_b).await;
        {
            let sandboxes = gate.sandboxes.lock().unwrap();
            assert!(!sandboxes.contains_key(&sbx_a));
            assert!(sandboxes.contains_key(&sbx_b));
        }
        drop(other);
    }

    #[tokio::test]
    async fn sandbox_waiters_never_hoard_pod_permits_from_other_sandboxes() {
        let gate = OpenConcurrencyGate::with_limits(4, 2);
        let sbx_a = SandboxId("sbx-a".into());
        let sbx_b = SandboxId("sbx-b".into());
        let sbx_c = SandboxId("sbx-c".into());

        // Fill `sbx-a`'s per-sandbox limit (2) and queue two more waiters on `sbx-a`.
        let a1 = gate.acquire(&sbx_a).await;
        let a2 = gate.acquire(&sbx_a).await;
        let mut a3 = Box::pin(gate.acquire(&sbx_a));
        let mut a4 = Box::pin(gate.acquire(&sbx_a));
        assert!(futures_util::poll!(a3.as_mut()).is_pending());
        assert!(futures_util::poll!(a4.as_mut()).is_pending());

        // Queued `sbx-a` waiters must not hold pod permits, so `sbx-b` immediately
        // gets the remaining 2 pod permits.
        assert_eq!(gate.pod.available_permits(), 2);
        let b1 = gate.acquire(&sbx_b).await;
        let b2 = gate.acquire(&sbx_b).await;
        assert_eq!(gate.pod.available_permits(), 0);

        // Now the pod limit (4) is full, so `sbx-c` blocks on the pod semaphore.
        let mut c1 = Box::pin(gate.acquire(&sbx_c));
        assert!(futures_util::poll!(c1.as_mut()).is_pending());

        drop(b1);
        let c1_permit = c1.await;
        drop(a1);
        drop(a2);
        drop(b2);
        drop(c1_permit);
        let _a3_permit = a3.await;
        let _a4_permit = a4.await;
    }

    #[tokio::test]
    async fn cancelling_pod_waiter_releases_sandbox_permit_immediately() {
        let gate = OpenConcurrencyGate::with_limits(2, 1);
        let sbx_a = SandboxId("sbx-a".into());
        let sbx_b = SandboxId("sbx-b".into());
        let sbx_c = SandboxId("sbx-c".into());

        let a1 = gate.acquire(&sbx_a).await;
        let b1 = gate.acquire(&sbx_b).await;

        // `c1` acquires `sbx-c`'s sole per-sandbox permit, then blocks on the full pod gate.
        let mut c1 = Box::pin(gate.acquire(&sbx_c));
        assert!(futures_util::poll!(c1.as_mut()).is_pending());

        // While `c1` is waiting on the pod gate, `c2` cannot acquire `sbx-c`.
        let mut c2 = Box::pin(gate.acquire(&sbx_c));
        assert!(futures_util::poll!(c2.as_mut()).is_pending());

        // Cancelling `c1` drops its already-held per-sandbox permit immediately,
        // allowing `c2` to proceed as soon as a pod permit frees up.
        drop(c1);
        drop(a1);
        let c2_permit = c2.await;
        drop(b1);
        drop(c2_permit);
    }
}
