//! Provider operations for a native Home snapshot.
use super::{
    native_home_snapshot_policy::{
        snapshot_content_pair, snapshot_epoch_is_present, snapshot_handle_has_content,
        snapshot_observation_name, snapshot_ready_evidence, snapshot_requires_source,
        snapshot_source_matches,
    },
    native_home_snapshot_validation::{
        dns_label, dns_subdomain, identity_value, is_already_exists, label_value,
        object_creation_time, parse_creation_time, SnapshotNameInput,
    },
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DynamicObject, PostParams},
    Api,
};
use std::future::Future;

// formal: blocked — Open or create the original named snapshot and keep source checks around its first observation. | Kubernetes Api and typed source and observation callbacks | Preserve Create readback and the source checks before and after creating or observing an uncut snapshot. | native_home_snapshot::native_snapshot_create_preserves_provider_and_source_order
pub async fn create_or_observe_snapshot<O, E, Verify, Observe>(
    snapshots: &Api<DynamicObject>,
    name: &str,
    desired: impl FnOnce() -> Result<DynamicObject, E>,
    verify_source: impl Fn() -> Verify,
    observe: impl FnOnce(DynamicObject) -> Observe,
    api_error: impl Fn(kube::Error) -> E,
    rejected: impl Fn(&str) -> E,
) -> Result<O, E>
where
    Verify: Future<Output = Result<(), E>> + Send,
    Observe: Future<Output = Result<O, E>> + Send,
{
    let existing = snapshots.get_opt(name).await.map_err(&api_error)?;
    let (snapshot, source_guard) = match existing {
        Some(snapshot) => {
            let creation_time = object_creation_time(&snapshot).map_err(&rejected)?;
            let source_guard = snapshot_requires_source(creation_time);
            if source_guard {
                verify_source().await?;
            }
            (snapshot, source_guard)
        }
        None => {
            verify_source().await?;
            let desired = desired()?;
            match snapshots.create(&PostParams::default(), &desired).await {
                Ok(_) => {}
                Err(error) if is_already_exists(&error) => {}
                Err(error) => return Err(api_error(error)),
            }
            let snapshot = snapshots.get(name).await.map_err(&api_error)?;
            verify_source().await?;
            (snapshot, true)
        }
    };
    let observed = observe(snapshot).await?;
    if source_guard {
        verify_source().await?;
    }
    Ok(observed)
}

// formal: blocked — Reobserve the exact existing snapshot by name using the original source-check order. | Kubernetes Api and typed source and observation callbacks | Reuse the actual recorded capture boundary and preserve source validation on both sides of the read. | native_home_snapshot::native_snapshot_create_preserves_provider_and_source_order
pub async fn reobserve_snapshot<O, E, Verify, Observe>(
    snapshots: &Api<DynamicObject>,
    name: &str,
    source_guard: bool,
    verify_source: impl Fn() -> Verify,
    observe: impl FnOnce(DynamicObject) -> Observe,
    api_error: impl FnOnce(kube::Error) -> E,
) -> Result<O, E>
where
    Verify: Future<Output = Result<(), E>> + Send,
    Observe: Future<Output = Result<O, E>> + Send,
{
    if source_guard {
        verify_source().await?;
    }
    let snapshot = snapshots.get(name).await.map_err(api_error)?;
    let observed = observe(snapshot).await?;
    if source_guard {
        verify_source().await?;
    }
    Ok(observed)
}

/// Borrowed fields from the original typed snapshot observation.
pub struct SnapshotObservationEvidence<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub creation_time: Option<&'a str>,
    pub content_name: Option<&'a str>,
    pub content_uid: Option<&'a str>,
    pub handle: Option<&'a str>,
    pub ready: bool,
}

// formal: blocked — Validate the original observation identity and receipt fields in order. | provider identity and RFC3339 parser | Distinguish invalid identity, creation time, incomplete content and incomplete copy evidence before ready admission. | native_home_snapshot::native_snapshot_observation_requires_exact_ready_evidence
pub fn validate_snapshot_observation(
    observation: SnapshotObservationEvidence<'_>,
    expected_name: &str,
) -> Result<(), &'static str> {
    if !snapshot_observation_name(observation.name, expected_name)
        || !identity_value(observation.uid)
    {
        return Err("invalid native home snapshot observation identity");
    }
    if let Some(value) = observation.creation_time {
        parse_creation_time(value)?;
    }
    if !snapshot_content_pair(
        observation.content_name,
        observation.content_uid,
        observation.content_name.is_some_and(identity_value),
        observation.content_uid.is_some_and(identity_value),
    ) {
        return Err("incomplete native snapshot content identity");
    }
    if !snapshot_handle_has_content(
        observation.handle,
        observation.content_name,
        observation.handle.is_some_and(identity_value),
    ) {
        return Err("incomplete native snapshot copy evidence");
    }
    if !snapshot_ready_evidence(
        observation.ready,
        observation.creation_time,
        observation.content_name,
        observation.content_uid,
        observation.handle,
    ) {
        return Err("ready native snapshot lacks immutable evidence");
    }
    Ok(())
}

// formal: blocked — Read the exact named source PVC and verify its original namespace and UID. | Kubernetes Api and typed provider error | Keep the GET result and the checked source identity and deletion state. | native_home_snapshot::native_snapshot_create_preserves_provider_and_source_order
pub async fn verify_snapshot_source<E>(
    volumes: &Api<PersistentVolumeClaim>,
    name: &str,
    namespace: &str,
    uid: &str,
    api_error: impl FnOnce(kube::Error) -> E,
    rejected: impl FnOnce(&str) -> E,
) -> Result<(), E> {
    let pvc = volumes.get(name).await.map_err(api_error)?;
    if !snapshot_source_matches(
        pvc.metadata.namespace.as_deref(),
        pvc.metadata.uid.as_deref(),
        pvc.metadata.deletion_timestamp.is_some(),
        namespace,
        uid,
    ) {
        return Err(rejected("native home snapshot source identity changed"));
    }
    Ok(())
}

// formal: blocked — Validate the original native snapshot request fields. | Kubernetes label and DNS observations | Require the positive epoch, both labels, exact class, source names and original UID. | native_home_snapshot::native_snapshot_observation_requires_exact_ready_evidence
pub fn validate_snapshot_request(request: SnapshotNameInput<'_>) -> Result<(), &'static str> {
    if !snapshot_epoch_is_present(request.epoch)
        || !label_value(request.backup_id)
        || !label_value(request.backup_of)
        || !dns_subdomain(request.snapshot_class)
        || !dns_label(request.namespace)
        || !dns_subdomain(request.pvc_name)
        || !identity_value(request.pvc_uid)
    {
        return Err("invalid native home snapshot request");
    }
    Ok(())
}
