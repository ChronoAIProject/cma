//! Field-selected Kubernetes Watches for native v2 Home allocation.

use std::time::Duration;

use futures_util::StreamExt;
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DynamicObject, WatchEvent, WatchParams},
    Api, ResourceExt,
};

use super::home_annotation_watch_policy::{
    home_watch_binding_uid, home_watch_can_read, home_watch_clears_cursor,
    home_watch_volume_matches, HomeWatchIdentity,
};

#[derive(Clone, Copy)]
pub struct WatchMessages {
    pub missing_uid: &'static str,
    pub missing_uid_during_wait: &'static str,
    pub changed_uid: &'static str,
    pub disappeared: &'static str,
    pub timed_out: &'static str,
}

pub const CLAIM_WATCH_MESSAGES: WatchMessages = WatchMessages {
    missing_uid: "native v2 claim UID missing",
    missing_uid_during_wait: "native v2 claim UID missing while waiting for binding",
    changed_uid: "native v2 Claim UID changed while waiting for binding",
    disappeared: "native v2 claim disappeared before binding",
    timed_out: "native v2 claim timed out waiting for Sandbox assignment",
};

pub const MEMBER_WATCH_MESSAGES: WatchMessages = WatchMessages {
    missing_uid: "native v2 Sandbox UID missing",
    missing_uid_during_wait: "native v2 Sandbox UID missing while waiting for readiness",
    changed_uid: "native v2 Sandbox UID changed while waiting for readiness",
    disappeared: "native v2 Sandbox disappeared before ready",
    timed_out: "native v2 Sandbox timed out waiting for readiness",
};

// formal: blocked — Continue the original field-selected binding Watch under one deadline. | Kubernetes Watch, named GET and Tokio elapsed time | Keep the original UID, last resource version, 410 reset and same-name reconciliation before reopening. | native_home_annotation_watch::binding_watch_refuses_replacement_and_retains_cursor
pub async fn watch_object_until<T, E>(
    api: &Api<DynamicObject>,
    initial: DynamicObject,
    timeout: Duration,
    messages: WatchMessages,
    check: impl Fn(&DynamicObject) -> Result<Option<T>, E>,
    api_error: impl Fn(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
    unavailable: impl Fn(&str) -> E,
    identity_conflict: impl Fn(&str) -> E,
) -> Result<T, E> {
    let name = initial.name_any();
    let expected_uid = initial
        .uid()
        .ok_or_else(|| rejected(messages.missing_uid))?;
    let mut last_rv = initial.resource_version().unwrap_or_default();
    let field_selector = format!("metadata.name={name}");
    let timeout_secs = timeout.as_secs().clamp(1, 290) as u32;

    let wait_fut = async {
        loop {
            let wp = WatchParams::default()
                .fields(&field_selector)
                .timeout(timeout_secs);
            match api.watch(&wp, &last_rv).await {
                Ok(stream) => {
                    tokio::pin!(stream);
                    while let Some(item) = stream.next().await {
                        match item {
                            Ok(WatchEvent::Added(obj) | WatchEvent::Modified(obj)) => {
                                verify_binding_uid(
                                    &obj,
                                    &expected_uid,
                                    messages,
                                    &rejected,
                                    &identity_conflict,
                                )?;
                                if let Some(rv) = obj.resource_version().filter(|v| !v.is_empty()) {
                                    last_rv = rv;
                                }
                                if let Some(done) = check(&obj)? {
                                    return Ok(done);
                                }
                            }
                            // Re-read by name to distinguish absence from a confirmed replacement.
                            Ok(WatchEvent::Deleted(_)) => break,
                            Ok(WatchEvent::Bookmark(bm)) => {
                                if !bm.metadata.resource_version.is_empty() {
                                    last_rv = bm.metadata.resource_version;
                                }
                            }
                            Ok(WatchEvent::Error(status)) => {
                                if home_watch_clears_cursor(status.code) {
                                    last_rv.clear();
                                }
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }
                Err(kube::Error::Api(status)) if home_watch_clears_cursor(status.code) => {
                    last_rv.clear()
                }
                Err(_) => {}
            }
            // Single-object reconciliation before re-opening the field-selected Watch.
            let Some(current) = api.get_opt(&name).await.map_err(&api_error)? else {
                return Err(unavailable(messages.disappeared));
            };
            verify_binding_uid(
                &current,
                &expected_uid,
                messages,
                &rejected,
                &identity_conflict,
            )?;
            if let Some(rv) = current.resource_version().filter(|v| !v.is_empty()) {
                last_rv = rv;
            }
            if let Some(done) = check(&current)? {
                return Ok(done);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };

    tokio::time::timeout(timeout, wait_fut)
        .await
        .map_err(|_| unavailable(messages.timed_out))?
}

/// Wait via a single-object field-selected Watch for a cold-claim PVC whose
/// Sandbox CR was bound milliseconds before the operator finished creating its
/// home PVC. Opens the Watch before re-checking `get_opt` so no creation race
/// can be missed and zero `LIST` calls are issued.
// formal: blocked — Wait for the original named PVC through its field-selected Watch. | Kubernetes Watch, optional read and Tokio elapsed time | In ordinary mode open Watch before GET. Watch-only uses its initial list without a GET. Preserve the original PVC name and timeout error. | native_home_annotation_watch::volume_watch_only_skips_the_named_get
pub async fn wait_volume_created<E>(
    api: &Api<PersistentVolumeClaim>,
    name: &str,
    timeout: Duration,
    use_watch_only: bool,
    api_error: impl Fn(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
    unavailable: impl Fn(&str) -> E,
) -> Result<PersistentVolumeClaim, E> {
    let field_selector = format!("metadata.name={name}");
    let timeout_secs = timeout.as_secs().clamp(1, 60) as u32;
    let wait_fut = async {
        loop {
            let wp = if use_watch_only {
                WatchParams::streaming_lists()
                    .fields(&field_selector)
                    .timeout(timeout_secs)
            } else {
                WatchParams::default()
                    .fields(&field_selector)
                    .timeout(timeout_secs)
            };
            match api.watch(&wp, "").await {
                Ok(stream) => {
                    tokio::pin!(stream);
                    if home_watch_can_read(use_watch_only) {
                        if let Some(pvc) = api.get_opt(name).await.map_err(&api_error)? {
                            return Ok(pvc);
                        }
                    }
                    while let Some(item) = stream.next().await {
                        match item {
                            Ok(WatchEvent::Added(pvc) | WatchEvent::Modified(pvc)) => {
                                if !home_watch_volume_matches(&pvc.name_any(), name) {
                                    return Err(rejected(
                                        "native v2 PVC watch returned unexpected metadata.name",
                                    ));
                                }
                                return Ok(pvc);
                            }
                            Ok(WatchEvent::Bookmark(_)) => {}
                            Ok(WatchEvent::Deleted(_) | WatchEvent::Error(_)) | Err(_) => break,
                        }
                    }
                }
                Err(_) => {
                    if home_watch_can_read(use_watch_only) {
                        if let Some(pvc) = api.get_opt(name).await.map_err(&api_error)? {
                            return Ok(pvc);
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    };
    tokio::time::timeout(timeout, wait_fut)
        .await
        .map_err(|_| unavailable("native v2 PVC timed out waiting for creation"))?
}

// formal: blocked — Bind the actual observed Kubernetes UID to the original Watch target. | Raw Kubernetes metadata and typed caller error | Carry the original UID and exact missing or replaced authority errors. | native_home_annotation_watch::binding_watch_refuses_replacement_and_retains_cursor
fn verify_binding_uid<E>(
    object: &DynamicObject,
    expected_uid: &str,
    messages: WatchMessages,
    rejected: impl FnOnce(&str) -> E,
    identity_conflict: impl FnOnce(&str) -> E,
) -> Result<(), E> {
    match home_watch_binding_uid(object.metadata.uid.as_deref(), expected_uid) {
        HomeWatchIdentity::Original => Ok(()),
        HomeWatchIdentity::Changed => Err(identity_conflict(messages.changed_uid)),
        HomeWatchIdentity::Missing => Err(rejected(messages.missing_uid_during_wait)),
    }
}
