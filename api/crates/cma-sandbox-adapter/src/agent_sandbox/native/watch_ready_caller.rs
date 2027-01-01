//! Layer 3 ownership and startup outcome for the named readiness Watch.
#[path = "watch_ready/timing_caller.rs"]
mod timing;

use std::time::Duration;

use crate::watch_ready::ReadinessWatches;
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};

use super::{
    api_error, claim_guard, model, parse_handle, rejected, startup_termination, target_startup,
    unavailable, AgentSandboxClient, PodBinding, TargetStartupExpectation, WaitReadyOutcome,
};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::{AdapterError, Result};

// formal: blocked — Run the original Layer 3 readiness callbacks on both selected Watch slots. | Kubernetes Watch, Tokio and Layer 3 error conversion | Keep the original provider refusal, transient classification and owned readiness result. | agent_sandbox::pool::watch_read_tests::reflector_mode_adopts_with_named_reads_and_watches_for_pod_readiness
async fn watch_sandbox_and_pod<T>(
    watches: &mut ReadinessWatches<'_>,
    on_backoff: impl FnMut(),
    on_state: impl FnMut(Option<&DynamicObject>, bool, Option<&Pod>, bool) -> Result<Option<T>>,
) -> Result<T> {
    watches
        .wait(
            api_error,
            watch_error_is_transient,
            || rejected("watch stream returned unexpected resource name"),
            on_backoff,
            on_state,
        )
        .await
}

// formal: blocked — Identify only the original transient Layer 3 Watch error. | Layer 3 AdapterError | Unavailable receives the delayed reconnect. Capacity and other original errors propagate. | watch_transience_matches_only_unavailable
fn watch_error_is_transient(error: &AdapterError) -> bool {
    matches!(error, AdapterError::Unavailable(_))
}

#[cfg(test)]
#[test]
fn watch_transience_matches_only_unavailable() {
    assert!(watch_error_is_transient(&AdapterError::Unavailable(
        "fixture".into()
    )));
    for error in [
        AdapterError::AtCapacity("fixture".into()),
        AdapterError::Rejected("fixture".into()),
        AdapterError::StaleFence { current_fence: 12 },
    ] {
        assert!(!watch_error_is_transient(&error));
    }
}

impl AgentSandboxClient {
    fn validate_watched_sandbox(&self, object: &DynamicObject, expected_uid: &str) -> Result<()> {
        self.owned(object)?;
        if object.uid().as_deref() != Some(expected_uid) {
            crate::native_http_observation::NativeHttpObservation::record_origin(
                cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure::AuthorityLost,
            );
            return Err(rejected("Sandbox name now belongs to a different UID"));
        }
        Ok(())
    }

    fn evaluate_binding_outcome(
        &self,
        object: &DynamicObject,
        owned_pod: Result<Pod>,
        target: Option<&TargetStartupExpectation>,
        resumed_generation: Option<u64>,
    ) -> Result<Option<WaitReadyOutcome>> {
        if object.metadata.deletion_timestamp.is_some() {
            return Ok(None);
        }
        if let Ok(pod) = &owned_pod {
            if let Some(expected) = target {
                if let Some(exit) = target_startup::nonzero_startup_exit(object, pod, expected) {
                    return Ok(Some(WaitReadyOutcome::TargetStartupExited(exit)));
                }
            }
            if let Some(reason) = claim_guard::terminal_waiting_reason(pod) {
                return Ok(Some(WaitReadyOutcome::WaitingBlocked {
                    reason,
                    boot: pod.uid().filter(|uid| !uid.is_empty()),
                    termination: startup_termination::termination(pod),
                }));
            }
        }
        let accept_started = resumed_generation.is_some_and(|expected| {
            model::is_resumed_native_vct_running(object)
                && object
                    .annotations()
                    .get("cma/runtime-generation")
                    .and_then(|value| value.parse::<u64>().ok())
                    == Some(expected)
        });
        if !accept_started && !model::ready(object) {
            return Ok(None);
        }
        let pod = match owned_pod {
            Ok(pod) => pod,
            Err(AdapterError::Unavailable(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let binding = if accept_started {
            model::runtime_pod_binding(object, &pod)
        } else {
            model::pod_binding(object, &pod)
        };
        match binding {
            Ok(binding) => Ok(Some(WaitReadyOutcome::Ready((
                object.clone(),
                pod,
                binding,
            )))),
            Err(AdapterError::Unavailable(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) async fn poll_binding_for_target(
        &self,
        runtime: &RuntimeHandle,
        target: Option<&TargetStartupExpectation>,
        resumed_generation: Option<u64>,
    ) -> Result<Option<WaitReadyOutcome>> {
        let (name, _) = parse_handle(runtime)?;
        let (object, pod) = tokio::join!(self.get(runtime), self.pods.get_opt(name));
        let Some(object) = object? else {
            return Ok(None);
        };
        let pod = if object.name_any() == name {
            pod
        } else {
            self.pods.get_opt(&object.name_any()).await
        };
        let owned_pod = pod
            .map_err(api_error)
            .and_then(|pod| self.owned_pod_from_opt(&object, pod));
        self.evaluate_binding_outcome(&object, owned_pod, target, resumed_generation)
    }

    pub(crate) async fn wait_ready_for_target_generation(
        &self,
        runtime: &RuntimeHandle,
        timeout: Duration,
        target: Option<&TargetStartupExpectation>,
        resumed_generation: Option<u64>,
    ) -> Result<WaitReadyOutcome> {
        if self.has_reflector() {
            let (name, uid) = parse_handle(runtime)?;
            let mut timing =
                timing::WaitTiming::new(self, runtime, name, uid, timeout, resumed_generation);
            let result = tokio::time::timeout(
                timeout,
                watch_sandbox_and_pod(
                    &mut timing.watches,
                    || {},
                    |sbx, _sbx_synced, pod, _pod_synced| {
                        if let Some(delay) = pod.and_then(|p| {
                            timing::SchedulingDelay::pending(p, &self.config, name, uid)
                        }) {
                            timing.delay = Some(delay);
                        }
                        let Some(object) = sbx else {
                            return Ok(None);
                        };
                        self.validate_watched_sandbox(object, uid)?;
                        let owned_pod = self.owned_pod_from_opt(object, pod.cloned());
                        self.evaluate_binding_outcome(object, owned_pod, target, resumed_generation)
                    },
                ),
            )
            .await;
            timing.outcome = match &result {
                Err(_) => "timeout",
                Ok(Err(_)) => "error",
                Ok(Ok(WaitReadyOutcome::Ready(_))) => "ready",
                Ok(Ok(WaitReadyOutcome::TargetStartupExited(_))) => "startup_exited",
                Ok(Ok(WaitReadyOutcome::WaitingBlocked { .. })) => "startup_blocked",
            };
            return result.map_err(|_| unavailable("Sandbox readiness is still pending"))?;
        }
        tokio::time::timeout(timeout, async {
            let started = tokio::time::Instant::now();
            loop {
                match self
                    .poll_binding_for_target(runtime, target, resumed_generation)
                    .await
                {
                    Ok(Some(outcome)) => return Ok(outcome),
                    Ok(None) | Err(AdapterError::Unavailable(_)) => {
                        tokio::time::sleep(super::observation::refresh_delay(started.elapsed()))
                            .await
                    }
                    Err(error) => return Err(error),
                }
            }
        })
        .await
        .map_err(|_| unavailable("Sandbox readiness is still pending"))?
    }

    pub(super) async fn watch_ready_for_create(
        &self,
        runtime: &RuntimeHandle,
    ) -> Result<(DynamicObject, Pod, PodBinding)> {
        let (name, uid) = parse_handle(runtime)?;
        let readiness = super::NativeReadinessObservation::default();
        let mut previous = None;
        claim_guard::bounded(
            "bind",
            &readiness,
            watch_sandbox_and_pod(
                &mut ReadinessWatches::new(&self.sandboxes, &self.pods, name, claim_guard::BUDGET),
                || readiness.set_pending(false),
                |sbx, sbx_synced, pod, pod_synced| {
                    let Some(member) = sbx else {
                        if sbx_synced {
                            readiness.set_pending(false);
                        }
                        return Ok(None);
                    };
                    self.validate_watched_sandbox(member, uid)?;
                    if member.name_any() != name {
                        readiness.set_pending(false);
                        return Err(rejected("guarded Sandbox name changed"));
                    }
                    if !sbx_synced || !pod_synced {
                        return Ok(None);
                    }
                    let pod = match self.owned_pod_from_opt(member, pod.cloned()) {
                        Ok(pod) => pod,
                        Err(AdapterError::Unavailable(_)) => {
                            readiness.set_pending(false);
                            return Ok(None);
                        }
                        Err(error) => {
                            readiness.set_pending(false);
                            return Err(error);
                        }
                    };
                    let observed = match claim_guard::sample(member, &pod) {
                        Ok(sample) => sample,
                        Err(AdapterError::Unavailable(_)) => {
                            readiness.set_pending(false);
                            return Ok(None);
                        }
                        Err(error) => {
                            readiness.set_pending(false);
                            return Err(error);
                        }
                    };
                    match claim_guard::validated_binding(observed, &mut previous) {
                        Ok(Some(binding)) => {
                            readiness.set_pending(false);
                            Ok(Some(binding))
                        }
                        Ok(None) => {
                            readiness.set_pending(true);
                            Ok(None)
                        }
                        Err(AdapterError::Unavailable(_)) => {
                            readiness.set_pending(false);
                            Ok(None)
                        }
                        Err(error) => {
                            readiness.set_pending(false);
                            Err(error)
                        }
                    }
                },
            ),
        )
        .await
    }
}
