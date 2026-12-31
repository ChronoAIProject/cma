use std::{collections::BTreeSet, future::Future};

use kube::{
    api::{DeleteParams, DynamicObject, ListParams, PostParams, Preconditions},
    Api,
};

use super::{
    home_export_job_release_policy::{
        export_delete_not_found, export_release_action, export_release_complete, ExportPodFields,
        ExportReleaseAction,
    },
    home_export_observation_policy::{export_creation_route, ExportCreateRoute},
    home_inventory_policy::{durable_home_cursor, durable_home_volume_identity},
    home_snapshot_identity::LABEL,
};

#[derive(Debug)]
pub enum HomeSnapshotInventoryError<E> {
    Provider(kube::Error),
    Record(E),
    DuplicateName,
    RepeatedCursor,
}

// formal: core — Return only a complete namespaced Snapshot inventory with unique identities and cursors. | provider::home_inventory_policy::durable_home_cursor
pub async fn inventory_home_snapshots<T, E>(
    claims: &Api<DynamicObject>,
    controller: &str,
    mut record: impl FnMut(&DynamicObject) -> Result<(String, T), E>,
) -> Result<Vec<T>, HomeSnapshotInventoryError<E>> {
    let mut params = ListParams::default()
        .labels(&format!("{LABEL}={controller}"))
        .limit(200);
    let mut cursors = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut entries = Vec::new();
    loop {
        let page = claims
            .list(&params)
            .await
            .map_err(HomeSnapshotInventoryError::Provider)?;
        for claim in page.items {
            let (name, entry) = record(&claim).map_err(HomeSnapshotInventoryError::Record)?;
            durable_home_volume_identity(&name, names.get(&name).map(String::as_str))
                .map_err(|_| HomeSnapshotInventoryError::DuplicateName)?;
            names.insert(name);
            entries.push(entry);
        }
        let observed = page.metadata.continue_.as_deref();
        let prior = observed
            .and_then(|token| cursors.get(token))
            .map(String::as_str);
        let Some(cursor) = durable_home_cursor(observed, prior)
            .map_err(|_| HomeSnapshotInventoryError::RepeatedCursor)?
        else {
            return Ok(entries);
        };
        params = params.continue_token(cursor);
        cursors.insert(cursor.to_owned());
    }
}

#[derive(Debug)]
pub enum HomeSnapshotCreateError<E> {
    Read(E),
    Provider(kube::Error),
}

// formal: core — Reuse the observed Snapshot or create once after absence with the same readback. | provider::home_export_observation_policy::export_creation_route
pub async fn create_home_snapshot<E, Read, ReadFuture>(
    claims: &Api<DynamicObject>,
    desired: &DynamicObject,
    mut read: Read,
) -> Result<DynamicObject, HomeSnapshotCreateError<E>>
where
    Read: FnMut() -> ReadFuture,
    ReadFuture: Future<Output = Result<Option<DynamicObject>, E>>,
{
    match export_creation_route(read().await.map_err(HomeSnapshotCreateError::Read)?) {
        ExportCreateRoute::Existing(claim) => Ok(claim),
        ExportCreateRoute::Missing => match claims.create(&PostParams::default(), desired).await {
            Ok(claim) => Ok(claim),
            Err(error) => {
                match export_creation_route(read().await.map_err(HomeSnapshotCreateError::Read)?) {
                    ExportCreateRoute::Existing(claim) => Ok(claim),
                    ExportCreateRoute::Missing => Err(HomeSnapshotCreateError::Provider(error)),
                }
            }
        },
    }
}

#[derive(Debug)]
pub enum HomeSnapshotReleaseError<E> {
    MissingVersion,
    Provider(kube::Error),
    Observe(E),
    Pending,
}

// formal: core — Address only the qualified version and finish only after exact release evidence. | provider::home_export_job_release_policy::export_release_action
pub async fn release_home_snapshot<E>(
    claims: &Api<DynamicObject>,
    captured: ExportPodFields<'_>,
    claim: &DynamicObject,
    read_current: impl Future<Output = Result<Option<DynamicObject>, E>>,
) -> Result<(), HomeSnapshotReleaseError<E>> {
    match export_release_action(
        None,
        captured,
        claim.metadata.resource_version.as_deref(),
        claim.metadata.deletion_timestamp.is_some(),
    ) {
        ExportReleaseAction::Refuse => return Err(HomeSnapshotReleaseError::MissingVersion),
        ExportReleaseAction::Observe => {}
        ExportReleaseAction::Delete { name, uid, version } => {
            let params = DeleteParams {
                preconditions: Some(Preconditions {
                    uid: Some(uid.to_owned()),
                    resource_version: Some(version.to_owned()),
                }),
                ..DeleteParams::default()
            };
            match claims.delete(name, &params).await {
                Ok(_) => (),
                Err(kube::Error::Api(response))
                    if export_delete_not_found(Some(response.reason.as_str())) =>
                {
                    return Ok(());
                }
                Err(error) => return Err(HomeSnapshotReleaseError::Provider(error)),
            }
        }
    }
    let observation = read_current
        .await
        .map_err(HomeSnapshotReleaseError::Observe)?;
    if export_release_complete(
        captured.uid,
        observation
            .as_ref()
            .map(|claim| claim.metadata.uid.as_deref()),
    ) {
        Ok(())
    } else {
        Err(HomeSnapshotReleaseError::Pending)
    }
}
