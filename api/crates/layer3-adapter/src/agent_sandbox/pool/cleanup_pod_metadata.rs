//! A cleanup needs a Pod collection version sampled after its producers closed.
//! Reuse a snapshot at that version, or advance it through the Pod watch.
use std::{collections::BTreeMap, sync::Arc};

use futures_util::{pin_mut, TryStreamExt};
use kube::{
    api::{DynamicObject, ListParams, WatchEvent, WatchParams},
    core::PartialObjectMeta,
    ResourceExt,
};

use super::{api_error, cleanup_inventory::PageCursor, unavailable, AgentSandboxPools, Result};

type Metadata = PartialObjectMeta<DynamicObject>;

#[derive(Clone, Default)]
pub(super) struct Snapshot {
    pub(super) version: String,
    pub(super) pods: BTreeMap<String, Metadata>,
}

impl AgentSandboxPools {
    pub(super) async fn cleanup_pod_metadata(&self, name: &str) -> Result<Arc<Snapshot>> {
        let mut shared = self.cleanup_pods.lock().await;
        if let Some(prior) = shared.as_ref() {
            let field = format!("metadata.name={name}");
            let barrier = if self.zero_list_enabled() {
                self.initial_pod_metadata(Some(&field)).await?.version
            } else {
                self.pods
                    .list_metadata(&ListParams::default().fields(&field))
                    .await
                    .map_err(api_error)?
                    .metadata
                    .resource_version
                    .unwrap_or_default()
            };
            if barrier.is_empty() || barrier == "0" {
                return Err(unavailable("Pod collection has no current version"));
            }
            if prior.version == barrier {
                return Ok(prior.clone());
            }
            // Drop the stale checkpoint before awaiting catch-up. If the
            // caller times out, the next cleanup can synchronize directly.
            let previous = prior.clone();
            *shared = None;
            if let Some(advanced) = self.advance_pod_metadata(&previous, &barrier).await? {
                let current = Arc::new(advanced);
                *shared = Some(current.clone());
                return Ok(current);
            }
        }
        // Initial synchronization, expired history or a closed watch that
        // did not reach the requested version. Never publish a partial image.
        let fresh = if self.zero_list_enabled() {
            self.initial_pod_metadata(None).await?
        } else {
            let mut image = Snapshot::default();
            let mut cursor = PageCursor::default();
            loop {
                let page = self
                    .pods
                    .list_metadata(&cursor.params())
                    .await
                    .map_err(api_error)?;
                let complete = cursor.accept(&page)?;
                image.version = page.metadata.resource_version.unwrap_or_default();
                for pod in page.items {
                    self.insert_pod(&mut image, pod)?;
                }
                if image.version == "0" {
                    return Err(unavailable("Pod collection has no current version"));
                }
                if complete {
                    break;
                }
            }
            image
        };
        let current = Arc::new(fresh);
        *shared = Some(current.clone());
        Ok(current)
    }

    fn insert_pod(&self, image: &mut Snapshot, pod: Metadata) -> Result<()> {
        if pod.namespace().as_deref() != Some(&self.config.namespace)
            || pod.metadata.uid.as_deref().is_none_or(str::is_empty)
            || pod.name_any().is_empty()
        {
            return Err(unavailable("incomplete Pod ownership metadata"));
        }
        image.pods.insert(pod.name_any(), pod);
        if image.pods.len() > 10_000 {
            return Err(unavailable("Pod inventory exceeds its bound"));
        }
        Ok(())
    }

    async fn initial_pod_metadata(&self, field: Option<&str>) -> Result<Snapshot> {
        let mut params = WatchParams::streaming_lists().timeout(30);
        if let Some(field) = field {
            params = params.fields(field);
        }
        let stream = self
            .pods
            .watch_metadata(&params, "")
            .await
            .map_err(api_error)?;
        pin_mut!(stream);
        let mut image = Snapshot::default();
        while let Some(event) = stream.try_next().await.map_err(api_error)? {
            match event {
                WatchEvent::Added(pod) => self.insert_pod(&mut image, pod)?,
                WatchEvent::Bookmark(end)
                    if end
                        .metadata
                        .annotations
                        .get("k8s.io/initial-events-end")
                        .is_some_and(|value| value == "true")
                        && !end.metadata.resource_version.is_empty()
                        && end.metadata.resource_version != "0" =>
                {
                    image.version = end.metadata.resource_version;
                    return Ok(image);
                }
                _ => break,
            }
        }
        Err(unavailable("incomplete initial Pod ownership watch"))
    }

    async fn advance_pod_metadata(
        &self,
        prior: &Snapshot,
        barrier: &str,
    ) -> Result<Option<Snapshot>> {
        // Resource versions are opaque. Only an exact match is a reusable
        // barrier. On a quiet namespace the field-selected read often matches
        // immediately. A closed watch can always recover from a fresh image.
        let stream = match self
            .pods
            .watch_metadata(&WatchParams::default().timeout(5), &prior.version)
            .await
        {
            Ok(stream) => stream,
            Err(kube::Error::Api(error)) if error.code == 410 => return Ok(None),
            Err(error) => return Err(api_error(error)),
        };
        pin_mut!(stream);
        let mut image = prior.clone();
        let mut saw_barrier = false;
        while let Some(event) = stream.try_next().await.map_err(api_error)? {
            let bookmark = matches!(&event, WatchEvent::Bookmark(_));
            let version = match event {
                WatchEvent::Added(pod) | WatchEvent::Modified(pod) => {
                    let version = pod.resource_version();
                    self.insert_pod(&mut image, pod)?;
                    version
                }
                WatchEvent::Deleted(pod) => {
                    if image
                        .pods
                        .get(&pod.name_any())
                        .is_none_or(|old| old.uid() != pod.uid())
                    {
                        return Err(unavailable("Pod watch deletion changed identity"));
                    }
                    image.pods.remove(&pod.name_any());
                    pod.resource_version()
                }
                WatchEvent::Bookmark(mark) => Some(mark.metadata.resource_version),
                WatchEvent::Error(error) if error.code == 410 => return Ok(None),
                WatchEvent::Error(_) => return Err(unavailable("Pod ownership watch failed")),
            };
            // Multiple objects may share a transaction version. Consume the
            // complete prefix through a bookmark before publishing the image.
            let version = version
                .filter(|rv| !rv.is_empty() && rv != "0")
                .ok_or_else(|| unavailable("Pod watch has no version"))?;
            saw_barrier |= version == barrier;
            if bookmark && saw_barrier {
                image.version = version;
                return Ok(Some(image));
            }
        }
        Ok(None)
    }
}
