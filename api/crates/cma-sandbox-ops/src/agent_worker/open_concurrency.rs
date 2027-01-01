//! Bounded concurrency for long-running `open_agent_complete` calls.
//!
//! Each Open occupies a native HTTP session and an unpooled request permit.
//! Keep room for ordinary runtime work as well as the adapter's protected reserves.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use cma_kit_http::concurrency::Limits;
use layer2_core::{platform::ConcurrencySettings, SandboxId};
use layer3_adapter::agent_sandbox::RuntimeCapacityConfig;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::open_concurrency_rules::{open_capacity_budget, open_positive_count};

/// Maximum concurrent `open_agent_complete` executions targeting the same
/// sandbox so concurrent agent creates do not stampede a single sandbox pod.
const MAX_CONCURRENT_AGENT_OPENS_PER_SANDBOX: usize = 2;

pub struct OpenConcurrencyGate {
    pod: Arc<Semaphore>,
    pod_limit: u16,
    settings: Option<Limits<ConcurrencySettings>>,
    per_sandbox_limit: usize,
    sandboxes: Mutex<HashMap<SandboxId, Weak<Semaphore>>>,
}

/// RAII permits held across an agent open's runtime inspection and
/// `open_agent_complete` exchange.
///
/// Field declaration order guarantees the pod permit is released before the
/// per-sandbox permit on drop.
pub struct OpenConcurrencyPermits {
    _pod: OwnedSemaphorePermit,
    _sandbox: OwnedSemaphorePermit,
}

impl OpenConcurrencyGate {
    // formal: blocked — Observe Adapter reservations and construct the semaphore pair under the original platform cap. | Adapter RuntimeCapacityConfig and Semaphore | open_capacity_budget and layer2_core::platform::agent_open_limit | open_concurrency::sandbox_wait_does_not_consume_shared_open_capacity
    pub fn new(capacity: RuntimeCapacityConfig) -> Self {
        let (sessions, requests) = open_capacity_budget(
            capacity.native_http_session_limit,
            RuntimeCapacityConfig::effective_session_reserve(capacity.native_http_session_reserve),
            capacity.request_limit,
            capacity.unpooled_request_reserve(),
        );
        let limit = layer2_core::platform::agent_open_limit(sessions, requests);
        Self::with_limits(limit, MAX_CONCURRENT_AGENT_OPENS_PER_SANDBOX)
    }

    // formal: no decision — Keep the provided watch receiver for the shared permit.
    pub fn with_settings(mut self, settings: Option<Limits<ConcurrencySettings>>) -> Self {
        self.settings = settings;
        self
    }

    // formal: blocked — Construct two positive Tokio semaphore limits and an empty weak registry. | Semaphore and Mutex | open_positive_count | open_concurrency::sandbox_wait_does_not_consume_shared_open_capacity
    fn with_limits(pod_limit: u16, per_sandbox_limit: usize) -> Self {
        assert!(
            open_positive_count(usize::from(pod_limit)),
            "pod open concurrency limit must be positive"
        );
        assert!(
            open_positive_count(per_sandbox_limit),
            "per-sandbox open concurrency limit must be positive"
        );
        Self {
            pod: Arc::new(Semaphore::new(usize::from(pod_limit))),
            pod_limit,
            settings: None,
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
    // formal: blocked — Hold the per-Sandbox permit before requesting the dynamic shared permit. | Tokio Semaphore and Kit HTTP concurrency driver | cma_kit_http::rules::effective_limit and cma_kit_http::rules::permits_required | open_concurrency::sandbox_wait_does_not_consume_shared_open_capacity
    pub async fn acquire(&self, sandbox_id: &SandboxId) -> OpenConcurrencyPermits {
        let sandbox = self.sandbox_semaphore(sandbox_id);
        let sandbox_permit = sandbox
            .acquire_owned()
            .await
            .expect("per-sandbox open concurrency semaphore never closes");
        let pod_permit = cma_kit_http::concurrency::acquire(
            &self.pod,
            u32::from(self.pod_limit),
            self.settings.clone(),
            |settings| settings.agent_open_concurrency,
        )
        .await
        .expect("per-pod open concurrency semaphore never closes");
        OpenConcurrencyPermits {
            _pod: pod_permit,
            _sandbox: sandbox_permit,
        }
    }

    // formal: blocked — Prune expired weak entries and reuse the live semaphore for the original Sandbox ID. | Mutex, weak ownership and HashMap entry | open_positive_count | open_concurrency::sandbox_wait_does_not_consume_shared_open_capacity
    fn sandbox_semaphore(&self, sandbox_id: &SandboxId) -> Arc<Semaphore> {
        let mut sandboxes = self
            .sandboxes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        sandboxes.retain(|_, weak| open_positive_count(weak.strong_count()));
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
        let gate = OpenConcurrencyGate::new(RuntimeCapacityConfig::default());
        assert_eq!(gate.pod.available_permits(), 4);
        assert_eq!(gate.per_sandbox_limit, 2);
    }

    fn capacity(
        sessions: usize,
        reserve: usize,
        requests: usize,
        request_reserve: usize,
    ) -> RuntimeCapacityConfig {
        RuntimeCapacityConfig {
            native_http_session_limit: sessions,
            native_http_session_reserve: reserve,
            request_limit: requests,
            request_reserve,
            ..Default::default()
        }
        .validate()
        .unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn one_hundred_opens_respect_the_smaller_ordinary_pool() {
        use std::time::Duration;
        for (runtime, limit) in [
            (capacity(108, 8, 108, 8), 33),
            (capacity(48, 12, 108, 8), 12),
            (capacity(108, 8, 24, 9), 5),
            (capacity(108, 8, 12, 0), 3),
            (capacity(16, 15, 108, 8), 1),
        ] {
            let gate = OpenConcurrencyGate::new(runtime);
            let started = tokio::time::Instant::now();
            let opens = (0..100).map(|i| {
                let gate = &gate;
                async move {
                    let _permit = gate.acquire(&SandboxId(format!("sandbox-{i}"))).await;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            });
            futures_util::future::join_all(opens).await;
            assert_eq!(
                started.elapsed(),
                Duration::from_millis(500 * 100_u64.div_ceil(limit))
            );
            assert_eq!(gate.pod.available_permits(), limit as usize);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn four_slow_sandboxes_do_not_block_unrelated_opens_on_a_larger_runtime() {
        use std::time::Duration;
        let gate = OpenConcurrencyGate::new(capacity(108, 8, 108, 8));
        let mut held = Vec::new();
        for i in 0..4 {
            held.push(gate.acquire(&SandboxId(format!("slow-{i}"))).await);
        }
        let others = (0..96).map(|i| {
            let gate = &gate;
            async move {
                let _permit = gate.acquire(&SandboxId(format!("other-{i}"))).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
        tokio::time::timeout(
            Duration::from_secs(3),
            futures_util::future::join_all(others),
        )
        .await
        .unwrap();
        assert_eq!(gate.pod.available_permits(), 29);
        drop(held);
        assert_eq!(gate.pod.available_permits(), 33);
    }

    #[tokio::test]
    async fn online_limits_drain_then_wake_without_revoking_or_exceeding_local_capacity() {
        let (tx, rx) = tokio::sync::watch::channel((0, Default::default()));
        let gate =
            OpenConcurrencyGate::new(RuntimeCapacityConfig::default()).with_settings(Some(rx));
        let change = |limit| {
            tx.send_modify(|(rev, settings)| {
                *rev += 1;
                settings.agent_open_concurrency = limit;
            })
        };
        let ids = (0..5).map(|n| SandboxId(n.to_string())).collect::<Vec<_>>();
        let first = gate.acquire(&ids[0]).await;
        let second = gate.acquire(&ids[1]).await;
        change(Some(1));
        let mut third = Box::pin(gate.acquire(&ids[2]));
        assert!(futures_util::poll!(third.as_mut()).is_pending());
        drop(second);
        assert!(futures_util::poll!(third.as_mut()).is_pending());
        change(Some(2));
        let third = third.await;
        let mut fourth = Box::pin(gate.acquire(&ids[3]));
        assert!(futures_util::poll!(fourth.as_mut()).is_pending());
        change(None);
        let fourth = fourth.await;
        change(Some(41));
        let fifth = gate.acquire(&ids[4]).await;
        let mut waiting = Box::pin(gate.acquire(&ids[1]));
        assert!(futures_util::poll!(waiting.as_mut()).is_pending());
        drop(first);
        drop(waiting.await);
        drop((third, fourth, fifth));
        assert_eq!(gate.pod.available_permits(), 4);
    }

    #[tokio::test]
    async fn unrelated_writes_preserve_fifo_and_cancelled_waiters_release_headroom() {
        let (tx, rx) = tokio::sync::watch::channel((0, Default::default()));
        let gate =
            OpenConcurrencyGate::new(RuntimeCapacityConfig::default()).with_settings(Some(rx));
        tx.send_modify(|(_, settings)| settings.agent_open_concurrency = Some(1));
        let a = SandboxId("a".into());
        let b = SandboxId("b".into());
        let first = gate.acquire(&a).await;
        let mut second = Box::pin(gate.acquire(&a));
        let mut third = Box::pin(gate.acquire(&b));
        assert!(futures_util::poll!(second.as_mut()).is_pending());
        assert!(futures_util::poll!(third.as_mut()).is_pending());
        tx.send_modify(|(_, settings)| settings.file_preview_concurrency = Some(2));
        assert!(futures_util::poll!(second.as_mut()).is_pending());
        drop(first);
        assert!(futures_util::poll!(third.as_mut()).is_pending());
        drop(second);
        drop(tx);
        drop(third.await);
        assert_eq!(gate.pod.available_permits(), 4);
    }

    #[tokio::test]
    async fn per_sandbox_cap_bounds_concurrent_opens_and_prunes_released_entries() {
        let gate = OpenConcurrencyGate::new(RuntimeCapacityConfig::default());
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
