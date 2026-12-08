//! WatchList single-object reads (`verb: "watch"`, 0 `GET`s, 0 `LIST`s) for Warm Pool v2.
//!
//! Under Kubernetes 1.27+ WatchList (`sendInitialEvents=true` + `allowWatchBookmarks=true` +
//! `resourceVersionMatch=NotOlderThan` with `resourceVersion=""` and
//! `fieldSelector=metadata.name={name}`), the API server immediately streams
//! `WatchEvent::Added(obj)` when `name` exists, followed immediately by a synthetic
//! `WatchEvent::Bookmark` carrying `"k8s.io/initial-events-end": "true"`.
//!
//! Because `metadata.name` is unique within a collection, `watch_get_opt` returns `Ok(Some(obj))`
//! as soon as `Added`/`Modified` arrives (after verifying `obj.name_any() == name`), and returns
//! `Ok(None)` only when the `k8s.io/initial-events-end` bookmark (or `Deleted` for `name`)
//! confirms absence.
use std::fmt::Debug;

use futures_util::StreamExt;
use kube::api::{WatchEvent, WatchParams};
use kube::{Api, ResourceExt};
use serde::de::DeserializeOwned;

pub(super) const INITIAL_EVENTS_END_ANNOTATION: &str = "k8s.io/initial-events-end";
const WATCH_GET_TIMEOUT_SECS: u32 = 30;

pub(super) fn validate_field_selector_name(name: &str) -> kube::Result<()> {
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

pub(super) fn is_initial_events_end(bm: &kube::core::watch::Bookmark) -> bool {
    bm.metadata
        .annotations
        .get(INITIAL_EVENTS_END_ANNOTATION)
        .map(String::as_str)
        == Some("true")
}

/// Read a single named Kubernetes resource via WatchList (`verb: "watch"`, 0 `GET`s) when
/// `use_watch` (`has_reflector()`) is enabled, or via `Api::get_opt` otherwise.
pub(super) async fn get_opt<K>(api: &Api<K>, name: &str, use_watch: bool) -> kube::Result<Option<K>>
where
    K: Clone + DeserializeOwned + Debug + ResourceExt,
{
    if use_watch {
        watch_get_opt(api, name).await
    } else {
        api.get_opt(name).await
    }
}

/// Read a required named Kubernetes resource via WatchList (`verb: "watch"`, 0 `GET`s) when
/// `use_watch` (`has_reflector()`) is enabled, returning a synthetic 404 `kube::Error::Api`
/// when the `k8s.io/initial-events-end` bookmark confirms absence, or via `Api::get` otherwise.
pub(super) async fn get<K>(api: &Api<K>, name: &str, use_watch: bool) -> kube::Result<K>
where
    K: Clone + DeserializeOwned + Debug + ResourceExt,
{
    if use_watch {
        watch_get(api, name).await
    } else {
        api.get(name).await
    }
}

pub(super) async fn watch_get<K>(api: &Api<K>, name: &str) -> kube::Result<K>
where
    K: Clone + DeserializeOwned + Debug + ResourceExt,
{
    watch_get_opt(api, name).await?.ok_or_else(|| {
        kube::Error::Api(
            kube::core::Status::failure(&format!("{name:?} not found"), "NotFound")
                .with_code(404)
                .boxed(),
        )
    })
}

pub(super) async fn watch_get_opt<K>(api: &Api<K>, name: &str) -> kube::Result<Option<K>>
where
    K: Clone + DeserializeOwned + Debug + ResourceExt,
{
    validate_field_selector_name(name)?;
    let field_selector = format!("metadata.name={name}");
    let wp = WatchParams::streaming_lists()
        .fields(&field_selector)
        .timeout(WATCH_GET_TIMEOUT_SECS);
    let stream = api.watch(&wp, "").await?;
    tokio::pin!(stream);
    while let Some(item) = stream.next().await {
        match item? {
            WatchEvent::Added(obj) | WatchEvent::Modified(obj) => {
                if obj.name_any() != name {
                    return Err(kube::Error::ReadEvents(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "WatchList single-object read returned unexpected metadata.name",
                    )));
                }
                return Ok(Some(obj));
            }
            WatchEvent::Deleted(obj) => {
                if obj.name_any() != name {
                    return Err(kube::Error::ReadEvents(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "WatchList single-object read returned unexpected deleted metadata.name",
                    )));
                }
                return Ok(None);
            }
            WatchEvent::Bookmark(bm) => {
                if is_initial_events_end(&bm) {
                    return Ok(None);
                }
            }
            WatchEvent::Error(status) => {
                if status.is_not_found() {
                    return Ok(None);
                }
                return Err(kube::Error::Api(status));
            }
        }
    }
    Err(kube::Error::ReadEvents(std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "WatchList single-object stream closed before initial-events-end bookmark",
    )))
}
