//! Event-driven field-selected Watch readiness waits for native Sandboxes and Pods.

use std::{fmt::Debug, pin::Pin, time::Duration};

use futures_util::{stream, Stream, StreamExt, TryStreamExt};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{DynamicObject, WatchEvent, WatchParams};
use kube::{Api, ResourceExt};
use serde::de::DeserializeOwned;
use tokio::time::Instant;

use super::watch_ready_policy::{
    readiness_watch_bookmark, readiness_watch_clear_checkpoint, readiness_watch_deleted_changed,
    readiness_watch_error, readiness_watch_exact_name, readiness_watch_initial_bookmark,
    readiness_watch_new_incarnation, readiness_watch_resource_version,
    readiness_watch_selector_allowed, readiness_watch_timeout_secs,
    readiness_watch_version_expired,
};
use super::watch_timing::ReadinessObservation;

type BoxWatchStream<'a, K> = Pin<Box<dyn Stream<Item = kube::Result<WatchEvent<K>>> + Send + 'a>>;

// formal: core — Validate the actual resource name and preserve the exact Kube request error. | agent_sandbox::watch_ready_policy::readiness_watch_selector_allowed
fn validate_field_selector_name(name: &str) -> kube::Result<()> {
    if !readiness_watch_selector_allowed(name) {
        return Err(kube::Error::BuildRequest(
            kube::core::request::Error::Validation(
                "invalid resource name for field-selected watch".into(),
            ),
        ));
    }
    Ok(())
}

// formal: core — Take the actual annotation value from the streaming-list bookmark. | agent_sandbox::watch_ready_policy::readiness_watch_initial_bookmark
fn is_initial_events_end(bm: &kube::core::watch::Bookmark) -> bool {
    readiness_watch_initial_bookmark(
        bm.metadata
            .annotations
            .get("k8s.io/initial-events-end")
            .map(String::as_str),
    )
}

enum WatchStep {
    Changed,
    Unchanged,
    Disconnected,
}

struct SingleObjectWatch<'a, K> {
    api: &'a Api<K>,
    name: &'a str,
    field_selector: String,
    timeout_secs: u32,
    stream: Option<BoxWatchStream<'a, K>>,
    current: Option<K>,
    synced: bool,
    last_rv: String,
    waiting_initial: bool,
    retry_at: Option<Instant>,
    attempts: u32,
    first_seen: Option<Instant>,
    last_change: Option<Instant>,
}

impl<'a, K> SingleObjectWatch<'a, K>
where
    K: Clone + DeserializeOwned + Debug + ResourceExt + Send + 'static,
{
    // formal: no decision — Construct the exact named streaming-list slot.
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
            retry_at: None,
            attempts: 0,
            first_seen: None,
            last_change: None,
        }
    }

    // formal: no decision — Export the exact slot fields for the existing timing observer.
    fn observation(&self) -> ReadinessObservation<'_, K> {
        ReadinessObservation {
            current: self.current.as_ref(),
            synced: self.synced,
            attempts: self.attempts,
            first_seen: self.first_seen,
            last_change: self.last_change,
        }
    }

    // formal: blocked — Resume the same open decoder after a sibling event. | Kube Watch and Tokio time | Clear a consumed retry delay, retain the open future across calls and reuse the exact checkpoint. | watch_ready::named_watch_rules_keep_the_original_observations
    async fn recv(&mut self) -> Option<kube::Result<WatchEvent<K>>> {
        if let Some(retry_at) = self.retry_at {
            tokio::time::sleep_until(retry_at).await;
            self.retry_at = None;
        }
        let stream = self.stream.get_or_insert_with(|| {
            self.attempts = self.attempts.saturating_add(1);
            self.waiting_initial = true;
            // Revalidate the named object on the same watch, even if the sibling changes
            // while this request is opening. A quiet object may have no further events.
            let params = WatchParams::streaming_lists()
                .fields(&self.field_selector)
                .timeout(self.timeout_secs);
            let api = self.api;
            let rv = self.last_rv.clone();
            // Keep the open future as well as the decoder across sibling selections.
            Box::pin(stream::once(async move { api.watch(&params, &rv).await }).try_flatten())
        });
        stream.next().await
    }

    // formal: blocked — Clear the original live snapshot and schedule the original transient pause. | Kube stream and Tokio time | Drop the original stream, retain the permitted version and use the same monotonic 50 ms. | watch_ready::named_watch_rules_keep_the_original_observations
    fn disconnect(&mut self, expired: bool, backoff: bool) -> WatchStep {
        self.stream = None;
        self.current = None;
        self.synced = false;
        if readiness_watch_clear_checkpoint(expired, self.waiting_initial) {
            self.last_rv.clear();
        }
        self.retry_at = backoff.then(|| Instant::now() + Duration::from_millis(50));
        WatchStep::Disconnected
    }

    // formal: blocked — Update the slot using the real Kube event and owned snapshot. | Kube Watch and original error callbacks | Read the original name, UID, generation, version and startup bookmark before publishing any change. | watch_ready::named_watch_rules_keep_the_original_observations
    fn handle_item<E>(
        &mut self,
        item: Option<kube::Result<WatchEvent<K>>>,
        classify: &impl Fn(kube::Error) -> E,
        transient: &impl Fn(&E) -> bool,
        wrong_name: &impl Fn() -> E,
    ) -> Result<WatchStep, E> {
        match item {
            Some(Ok(WatchEvent::Added(obj) | WatchEvent::Modified(obj))) => {
                if !readiness_watch_exact_name(&obj.name_any(), self.name) {
                    return Err(wrong_name());
                }
                if let Some(rv) = obj
                    .resource_version()
                    .filter(|v| readiness_watch_resource_version(Some(v)).is_some())
                {
                    self.last_rv = rv;
                }
                let now = Instant::now();
                if readiness_watch_new_incarnation(
                    self.current.as_ref().map(|previous| {
                        (previous.meta().uid.as_deref(), previous.meta().generation)
                    }),
                    obj.meta().uid.as_deref(),
                    obj.meta().generation,
                ) {
                    self.first_seen = Some(now);
                }
                self.last_change = Some(now);
                self.current = Some(obj);
                self.synced = true;
                Ok(WatchStep::Changed)
            }
            Some(Ok(WatchEvent::Deleted(obj))) => {
                if !readiness_watch_exact_name(&obj.name_any(), self.name) {
                    return Err(wrong_name());
                }
                if let Some(rv) = obj
                    .resource_version()
                    .filter(|v| readiness_watch_resource_version(Some(v)).is_some())
                {
                    self.last_rv = rv;
                }
                let had_current = self.current.take().is_some();
                let was_synced = self.synced;
                self.synced = true;
                Ok(
                    if readiness_watch_deleted_changed(had_current, was_synced) {
                        WatchStep::Changed
                    } else {
                        WatchStep::Unchanged
                    },
                )
            }
            Some(Ok(WatchEvent::Bookmark(bm))) => {
                if readiness_watch_resource_version(Some(&bm.metadata.resource_version)).is_some() {
                    self.last_rv = bm.metadata.resource_version.clone();
                }
                let (waiting, synced, changed) = readiness_watch_bookmark(
                    self.waiting_initial,
                    self.synced,
                    is_initial_events_end(&bm),
                );
                self.waiting_initial = waiting;
                self.synced = synced;
                Ok(if changed {
                    WatchStep::Changed
                } else {
                    WatchStep::Unchanged
                })
            }
            Some(Ok(WatchEvent::Error(status))) | Some(Err(kube::Error::Api(status))) => {
                if readiness_watch_version_expired(status.code) {
                    return Ok(self.disconnect(true, false));
                }
                self.watch_error(classify(kube::Error::Api(status)), transient)
            }
            Some(Err(error)) => self.watch_error(classify(error), transient),
            None => Ok(self.disconnect(false, self.waiting_initial)),
        }
    }
    // formal: blocked — Honor the established error classification and its corresponding reconnect behavior. | Layer 3 Kubernetes error conversion | Propagate the original permanent error and delay only the transient error. | watch_ready::tests::named_watch_routes_startup_bookmarks_and_provider_errors
    fn watch_error<E>(
        &mut self,
        error: E,
        transient: &impl Fn(&E) -> bool,
    ) -> Result<WatchStep, E> {
        let retry = transient(&error);
        readiness_watch_error(error, retry)?;
        Ok(self.disconnect(false, true))
    }
}

pub struct ReadinessWatches<'a> {
    member: SingleObjectWatch<'a, DynamicObject>,
    pod: SingleObjectWatch<'a, Pod>,
}

impl<'a> ReadinessWatches<'a> {
    // formal: core — Apply the original bounded watch timeout to both named provider slots. | agent_sandbox::watch_ready_policy::readiness_watch_timeout_secs
    pub fn new(
        sandboxes: &'a Api<DynamicObject>,
        pods: &'a Api<Pod>,
        name: &'a str,
        timeout: Duration,
    ) -> Self {
        let seconds = readiness_watch_timeout_secs(timeout.as_secs());
        Self {
            member: SingleObjectWatch::new(sandboxes, name, seconds),
            pod: SingleObjectWatch::new(pods, name, seconds),
        }
    }

    // formal: no decision — Borrow the original requested name held by both slots.
    pub fn name(&self) -> &str {
        self.member.name
    }

    // formal: no decision — Borrow the exact latest observations and their timestamps.
    pub fn observations(
        &self,
    ) -> (
        ReadinessObservation<'_, DynamicObject>,
        ReadinessObservation<'_, Pod>,
    ) {
        (self.member.observation(), self.pod.observation())
    }

    // formal: blocked — Wait on either of the two original providers and deliver the changed snapshot. | Tokio select and original ownership/outcome callback | Preserve sibling cancellation, the reconnect notification and the unchanged state behavior. | watch_ready::named_watch_rules_keep_the_original_observations
    pub async fn wait<T, E>(
        &mut self,
        classify: impl Fn(kube::Error) -> E,
        transient: impl Fn(&E) -> bool,
        wrong_name: impl Fn() -> E,
        mut on_backoff: impl FnMut(),
        mut on_state: impl FnMut(
            Option<&DynamicObject>,
            bool,
            Option<&Pod>,
            bool,
        ) -> Result<Option<T>, E>,
    ) -> Result<T, E> {
        validate_field_selector_name(self.member.name).map_err(&classify)?;
        loop {
            let step = tokio::select! {
                item = self.member.recv() => self.member.handle_item(item, &classify, &transient, &wrong_name)?,
                item = self.pod.recv() => self.pod.handle_item(item, &classify, &transient, &wrong_name)?,
            };
            match step {
                WatchStep::Unchanged => continue,
                WatchStep::Disconnected => {
                    on_backoff();
                    continue;
                }
                WatchStep::Changed => {}
            }
            if let Some(done) = on_state(
                self.member.current.as_ref(),
                self.member.synced,
                self.pod.current.as_ref(),
                self.pod.synced,
            )? {
                return Ok(done);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kube::{client::Body, Client};
    use serde_json::json;
    use std::convert::Infallible;

    #[tokio::test(start_paused = true)]
    async fn named_watch_routes_startup_bookmarks_and_provider_errors() {
        for name in ["", "/member", "member/"] {
            assert!(matches!(
                validate_field_selector_name(name),
                Err(kube::Error::BuildRequest(kube::core::request::Error::Validation(message)))
                    if message == "invalid resource name for field-selected watch"
            ));
        }
        assert!(validate_field_selector_name("member").is_ok());
        let service = tower::service_fn(|_: http::Request<Body>| async {
            Ok::<_, Infallible>(http::Response::new(Body::empty()))
        });
        let api = Api::<Pod>::namespaced(Client::new(service, "fixture"), "fixture");
        let mut watch = SingleObjectWatch::new(&api, "named", 30);
        watch.waiting_initial = true;
        let classify = |error| match error {
            kube::Error::Api(status) => (status.code, status.message),
            other => panic!("unexpected provider error: {other}"),
        };
        let transient = |error: &(u16, String)| error.0 == 503;
        let wrong_name = || panic!("unexpected name");
        let bookmark = |value: &str, rv: &str| {
            Some(Ok(serde_json::from_value(json!({
                "type":"BOOKMARK","object":{"apiVersion":"v1","kind":"Pod","metadata":{
                    "resourceVersion":rv,"annotations":{"k8s.io/initial-events-end":value}
                }},
            }))
            .unwrap()))
        };
        assert!(matches!(
            watch.handle_item(bookmark("false", "one"), &classify, &transient, &wrong_name),
            Ok(WatchStep::Unchanged)
        ));
        assert!(watch.waiting_initial && !watch.synced);
        assert_eq!(watch.last_rv, "one");
        assert!(matches!(
            watch.handle_item(bookmark("true", "two"), &classify, &transient, &wrong_name),
            Ok(WatchStep::Changed)
        ));
        assert!(!watch.waiting_initial && watch.synced);
        watch.waiting_initial = true;
        assert!(matches!(
            watch.handle_item(
                bookmark("true", "three"),
                &classify,
                &transient,
                &wrong_name
            ),
            Ok(WatchStep::Unchanged)
        ));
        assert!(!watch.waiting_initial && watch.synced);
        assert_eq!(watch.last_rv, "three");

        let failure = |code| {
            Some(Ok(serde_json::from_value(json!({
                "type":"ERROR","object":{"status":"Failure","reason":"fixture",
                    "message":"original provider error","code":code},
            }))
            .unwrap()))
        };
        assert!(matches!(
            watch.handle_item(failure(403), &classify, &transient, &wrong_name),
            Err((403, message)) if message == "original provider error"
        ));
        assert!(watch.synced && watch.retry_at.is_none());
        let now = Instant::now();
        assert!(matches!(
            watch.handle_item(failure(503), &classify, &transient, &wrong_name),
            Ok(WatchStep::Disconnected)
        ));
        assert!(!watch.synced);
        assert_eq!(watch.retry_at, Some(now + Duration::from_millis(50)));
        assert_eq!(watch.last_rv, "three");

        assert!(matches!(
            watch.handle_item(failure(410), &classify, &transient, &wrong_name),
            Ok(WatchStep::Disconnected)
        ));
        assert!(watch.retry_at.is_none());
        assert!(watch.last_rv.is_empty());
    }
}
