use std::{collections::BTreeSet, future::Future};

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DeleteParams, ListParams, PostParams, Preconditions},
    Api,
};

use super::{
    home_export_job_release_policy::{
        export_delete_not_found, export_release_action, export_release_complete, ExportPodFields,
        ExportReleaseAction,
    },
    home_export_observation_policy::{export_creation_route, ExportCreateRoute},
    home_inventory_policy::{durable_home_cursor, durable_home_volume_identity},
    home_snapshot_view_identity::LABEL,
};

#[derive(Debug)]
pub enum HomeViewInventoryError<E> {
    Provider(kube::Error),
    Record(E),
    Conflict,
}

// formal: core — Return only a complete namespaced view inventory with unique identities and cursors. | provider::home_inventory_policy::durable_home_cursor
pub async fn inventory_home_views<T, E>(
    claims: &Api<PersistentVolumeClaim>,
    controller: &str,
    mut record: impl FnMut(&PersistentVolumeClaim) -> Result<(String, T), E>,
) -> Result<Vec<T>, HomeViewInventoryError<E>> {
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
            .map_err(HomeViewInventoryError::Provider)?;
        for claim in page.items {
            let (name, entry) = record(&claim).map_err(HomeViewInventoryError::Record)?;
            durable_home_volume_identity(&name, names.get(&name).map(String::as_str))
                .map_err(|_| HomeViewInventoryError::Conflict)?;
            names.insert(name);
            entries.push(entry);
        }
        let observed = page.metadata.continue_.as_deref();
        let prior = observed
            .and_then(|token| cursors.get(token))
            .map(String::as_str);
        let Some(cursor) =
            durable_home_cursor(observed, prior).map_err(|_| HomeViewInventoryError::Conflict)?
        else {
            return Ok(entries);
        };
        params = params.continue_token(cursor);
        cursors.insert(cursor.to_owned());
    }
}

#[derive(Debug)]
pub enum HomeViewCreateError<E> {
    Read(E),
    Provider(kube::Error),
}

// formal: core — Reuse the observed PVC or create once after absence with the same readback. | provider::home_export_observation_policy::export_creation_route
pub async fn create_home_view<E, Read, ReadFuture>(
    claims: &Api<PersistentVolumeClaim>,
    desired: &PersistentVolumeClaim,
    mut read: Read,
) -> Result<PersistentVolumeClaim, HomeViewCreateError<E>>
where
    Read: FnMut() -> ReadFuture,
    ReadFuture: Future<Output = Result<Option<PersistentVolumeClaim>, E>>,
{
    match export_creation_route(read().await.map_err(HomeViewCreateError::Read)?) {
        ExportCreateRoute::Existing(claim) => Ok(claim),
        ExportCreateRoute::Missing => match claims.create(&PostParams::default(), desired).await {
            Ok(claim) => Ok(claim),
            Err(error) => {
                match export_creation_route(read().await.map_err(HomeViewCreateError::Read)?) {
                    ExportCreateRoute::Existing(claim) => Ok(claim),
                    ExportCreateRoute::Missing => Err(HomeViewCreateError::Provider(error)),
                }
            }
        },
    }
}

#[derive(Debug)]
pub enum HomeViewReleaseError<E> {
    Conflict,
    Provider(kube::Error),
    Observe(E),
    Pending,
}

// formal: core — Address only the qualified version and finish only after exact release evidence. | provider::home_export_job_release_policy::export_release_action
pub async fn release_home_view<E>(
    claims: &Api<PersistentVolumeClaim>,
    recorded: Option<ExportPodFields<'_>>,
    captured: ExportPodFields<'_>,
    claim: &PersistentVolumeClaim,
    read_current: impl Future<Output = Result<Option<PersistentVolumeClaim>, E>>,
) -> Result<(), HomeViewReleaseError<E>> {
    match export_release_action(
        recorded,
        captured,
        claim.metadata.resource_version.as_deref(),
        claim.metadata.deletion_timestamp.is_some(),
    ) {
        ExportReleaseAction::Refuse => return Err(HomeViewReleaseError::Conflict),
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
                Err(error) => return Err(HomeViewReleaseError::Provider(error)),
            }
        }
    }
    let observation = read_current.await.map_err(HomeViewReleaseError::Observe)?;
    if export_release_complete(
        captured.uid,
        observation
            .as_ref()
            .map(|claim| claim.metadata.uid.as_deref()),
    ) {
        Ok(())
    } else {
        Err(HomeViewReleaseError::Pending)
    }
}
