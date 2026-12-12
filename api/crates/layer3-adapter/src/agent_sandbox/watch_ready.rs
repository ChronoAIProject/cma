//! Event-driven field-selected Watch readiness waits (`0 GETs`, `0` polling loops) for Warm Pool v2.
mod timing;

use std::fmt::Debug;
use std::pin::Pin;
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{DynamicObject, WatchEvent, WatchParams};
use kube::{Api, ResourceExt};
use serde::de::DeserializeOwned;
use tokio::time::Instant;

use super::{
    api_error, claim_guard, model, parse_handle, rejected, startup_termination, target_startup,
    unavailable, AgentSandboxClient, PodBinding, TargetStartupExpectation, WaitReadyOutcome,
};
use crate::{AdapterError, Result, RuntimeHandle};

type BoxWatchStream<K> = Pin<Box<dyn Stream<Item = kube::Result<WatchEvent<K>>> + Send>>;

fn validate_field_selector_name(name: &str) -> kube::Result<()> {
    if name.is_empty()
        || name
            .chars()
            .any(|ch| matches!(ch, ',' | '=' | '\\' | '/') || ch.is_control())
    {
        return Err(kube::Error::BuildRequest(
            kube::core::request::Error::Validation(
                "invalid resource name for field-selected watch".into(),
            ),
        ));
    }
    Ok(())
}

fn is_initial_events_end(bm: &kube::core::watch::Bookmark) -> bool {
    bm.metadata
        .annotations
        .get("k8s.io/initial-events-end")
        .map(String::as_str)
        == Some("true")
}

enum WatchStep {
    Changed,
    Unchanged,
    Backoff,
}

struct SingleObjectWatch<'a, K> {
    api: &'a Api<K>,
    name: &'a str,
    field_selector: String,
    timeout_secs: u32,
    stream: Option<BoxWatchStream<K>>,
    current: Option<K>,
    synced: bool,
    last_rv: String,
    waiting_initial: bool,
    saw_in_initial: bool,
    attempts: u32,
    first_seen: Option<Instant>,
    last_change: Option<Instant>,
}

impl<'a, K> SingleObjectWatch<'a, K>
where
    K: Clone + DeserializeOwned + Debug + ResourceExt + Send + 'static,
{
    fn new(api: &'a Api<K>, name: &'a str, timeout_secs: u32) -> Self {
        Self {
            api,
            name,
            field_selector: format!("metadata.name={name}"),
            timeout_secs,
            stream: None,
            current: None,
            synced: false,
            last_rv: String::new(),
            waiting_initial: false,
            saw_in_initial: false,
            attempts: 0,
            first_seen: None,
            last_change: None,
        }
    }

    async fn ensure_connected(&mut self) -> Result<WatchStep> {
        if self.stream.is_some() {
            return Ok(WatchStep::Unchanged);
        }
        let wp = if self.last_rv.is_empty() {
            self.waiting_initial = true;
            self.saw_in_initial = false;
            WatchParams::streaming_lists()
                .fields(&self.field_selector)
                .timeout(self.timeout_secs)
        } else {
            self.waiting_initial = false;
            WatchParams::default()
                .fields(&self.field_selector)
                .timeout(self.timeout_secs)
        };
        self.attempts = self.attempts.saturating_add(1);
        match self.api.watch(&wp, &self.last_rv).await {
            Ok(stream) => {
                self.stream = Some(Box::pin(stream));
                Ok(WatchStep::Unchanged)
            }
            Err(kube::Error::Api(status)) if status.code == 410 => {
                self.last_rv.clear();
                Ok(WatchStep::Unchanged)
            }
            Err(error) => match api_error(error) {
                AdapterError::Unavailable(_) => Ok(WatchStep::Backoff),
                permanent => Err(permanent),
            },
        }
    }

    async fn recv(&mut self) -> Option<kube::Result<WatchEvent<K>>> {
        self.stream
            .as_mut()
            .expect("watch stream connected before select")
            .next()
            .await
    }

    fn handle_item(&mut self, item: Option<kube::Result<WatchEvent<K>>>) -> Result<WatchStep> {
        match item {
            Some(Ok(WatchEvent::Added(obj) | WatchEvent::Modified(obj))) => {
                if obj.name_any() != self.name {
                    return Err(rejected("watch stream returned unexpected resource name"));
                }
                if let Some(rv) = obj.resource_version().filter(|v| !v.is_empty()) {
                    self.last_rv = rv;
                }
                if self.waiting_initial {
                    self.saw_in_initial = true;
                }
                let now = Instant::now();
                if self.current.as_ref().is_none_or(|previous| {
                    previous.meta().uid != obj.meta().uid
                        || previous.meta().generation != obj.meta().generation
                }) {
                    self.first_seen = Some(now);
                }
                self.last_change = Some(now);
                self.current = Some(obj);
                self.synced = true;
                Ok(WatchStep::Changed)
            }
            Some(Ok(WatchEvent::Deleted(obj))) => {
                if obj.name_any() != self.name {
                    return Err(rejected("watch stream returned unexpected resource name"));
                }
                if let Some(rv) = obj.resource_version().filter(|v| !v.is_empty()) {
                    self.last_rv = rv;
                }
                let had_current = self.current.take().is_some();
                let became_synced = !self.synced;
                self.synced = true;
                Ok(if had_current || became_synced {
                    WatchStep::Changed
                } else {
                    WatchStep::Unchanged
                })
            }
            Some(Ok(WatchEvent::Bookmark(bm))) => {
                if !bm.metadata.resource_version.is_empty() {
                    self.last_rv = bm.metadata.resource_version.clone();
                }
                if self.waiting_initial && is_initial_events_end(&bm) {
                    self.waiting_initial = false;
                    let cleared = if !self.saw_in_initial {
                        self.current.take().is_some()
                    } else {
                        false
                    };
                    let became_synced = !self.synced;
                    self.synced = true;
                    if cleared || became_synced {
                        return Ok(WatchStep::Changed);
                    }
                }
                Ok(WatchStep::Unchanged)
            }
            Some(Ok(WatchEvent::Error(status))) => {
                self.stream = None;
                if status.code == 410 {
                    self.last_rv.clear();
                    return Ok(WatchStep::Unchanged);
                }
                match api_error(kube::Error::Api(status)) {
                    AdapterError::Unavailable(_) => Ok(WatchStep::Backoff),
                    permanent => Err(permanent),
                }
            }
            Some(Err(error)) => {
                self.stream = None;
                match api_error(error) {
                    AdapterError::Unavailable(_) => Ok(WatchStep::Backoff),
                    permanent => Err(permanent),
                }
            }
            None => {
                self.stream = None;
                if self.waiting_initial {
                    self.last_rv.clear();
                    return Ok(WatchStep::Backoff);
                }
                Ok(WatchStep::Unchanged)
            }
        }
    }
}

struct ReadinessWatches<'a> {
    member: SingleObjectWatch<'a, DynamicObject>,
    pod: SingleObjectWatch<'a, Pod>,
}

impl<'a> ReadinessWatches<'a> {
    fn new(client: &'a AgentSandboxClient, name: &'a str, timeout: Duration) -> Self {
        let seconds = timeout.as_secs().clamp(1, 290) as u32;
        Self {
            member: SingleObjectWatch::new(&client.sandboxes, name, seconds),
            pod: SingleObjectWatch::new(&client.pods, name, seconds),
        }
    }
}

async fn watch_sandbox_and_pod<T>(
    watches: &mut ReadinessWatches<'_>,
    mut on_backoff: impl FnMut(),
    mut on_state: impl FnMut(Option<&DynamicObject>, bool, Option<&Pod>, bool) -> Result<Option<T>>,
) -> Result<T> {
    let ReadinessWatches {
        member: sbx_watch,
        pod: pod_watch,
    } = watches;
    validate_field_selector_name(sbx_watch.name).map_err(api_error)?;
    loop {
        let (sbx_conn, pod_conn) =
            tokio::try_join!(sbx_watch.ensure_connected(), pod_watch.ensure_connected())?;
        if matches!(sbx_conn, WatchStep::Backoff) || matches!(pod_conn, WatchStep::Backoff) {
            on_backoff();
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        }
        if sbx_watch.stream.is_none() || pod_watch.stream.is_none() {
            continue;
        }
        let step = tokio::select! {
            item = sbx_watch.recv() => sbx_watch.handle_item(item)?,
            item = pod_watch.recv() => pod_watch.handle_item(item)?,
        };
        match step {
            WatchStep::Unchanged => continue,
            WatchStep::Backoff => {
                on_backoff();
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            WatchStep::Changed => {}
        }
        if let Some(done) = on_state(
            sbx_watch.current.as_ref(),
            sbx_watch.synced,
            pod_watch.current.as_ref(),
            pod_watch.synced,
        )? {
            return Ok(done);
        }
    }
}

impl AgentSandboxClient {
    fn validate_watched_sandbox(&self, object: &DynamicObject, expected_uid: &str) -> Result<()> {
        self.owned(object)?;
        if object.uid().as_deref() != Some(expected_uid) {
            crate::hosted::NativeHttpObservation::record_origin(
                crate::owner_protocol::ReceiverSettlementFailure::AuthorityLost,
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
                &mut ReadinessWatches::new(self, name, claim_guard::BUDGET),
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
