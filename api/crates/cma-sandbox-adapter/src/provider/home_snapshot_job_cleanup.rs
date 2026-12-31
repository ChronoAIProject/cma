use std::{collections::BTreeSet, future::Future};

use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::{DeleteParams, ListParams, Preconditions},
    Api,
};

use super::{
    home_export_job_release_policy::{
        export_delete_not_found, export_release_action, export_release_complete, ExportPodFields,
        ExportReleaseAction,
    },
    home_inventory_policy::{durable_home_cursor, durable_home_volume_identity},
    home_snapshot_job_manifest::LABEL,
};

#[derive(Debug)]
pub enum ExportInventoryError<E> {
    List(kube::Error),
    Record(E),
    Conflict,
}

#[derive(Debug)]
pub enum ExportReleaseError<E> {
    Conflict,
    Delete(kube::Error),
    Observe(E),
    Pending,
}

// formal: core — Return only a complete inventory with qualified names and continuations. | provider::home_inventory_policy::durable_home_cursor
pub async fn export_job_inventory<T, E>(
    pods: &Api<Pod>,
    controller: &str,
    mut validated: impl FnMut(&Pod) -> Result<(String, T), E>,
) -> Result<Vec<T>, ExportInventoryError<E>> {
    let mut params = ListParams::default()
        .labels(&format!("{LABEL}={controller}"))
        .limit(200);
    let mut names = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut result = Vec::new();
    loop {
        let page = pods
            .list(&params)
            .await
            .map_err(ExportInventoryError::List)?;
        for pod in page.items {
            let (name, item) = validated(&pod).map_err(ExportInventoryError::Record)?;
            let prior = names.get(&name).map(String::as_str);
            durable_home_volume_identity(&name, prior)
                .map_err(|_| ExportInventoryError::Conflict)?;
            names.insert(name);
            result.push(item);
        }
        let observed = page.metadata.continue_.as_deref();
        let prior = observed
            .and_then(|token| cursors.get(token))
            .map(String::as_str);
        let Some(cursor) =
            durable_home_cursor(observed, prior).map_err(|_| ExportInventoryError::Conflict)?
        else {
            return Ok(result);
        };
        params = params.continue_token(cursor);
        cursors.insert(cursor.to_owned());
    }
}

// formal: core — Act on the exact original Pod fence and finish only after a qualifying observation. | provider::home_export_job_release_policy::export_release_action
pub async fn release_export_job<E>(
    pods: &Api<Pod>,
    recorded: Option<ExportPodFields<'_>>,
    actual: ExportPodFields<'_>,
    pod: &Pod,
    read_current: impl Future<Output = Result<Option<Pod>, E>>,
) -> Result<(), ExportReleaseError<E>> {
    match export_release_action(
        recorded,
        actual,
        pod.metadata.resource_version.as_deref(),
        pod.metadata.deletion_timestamp.is_some(),
    ) {
        ExportReleaseAction::Refuse => return Err(ExportReleaseError::Conflict),
        ExportReleaseAction::Observe => {}
        ExportReleaseAction::Delete { name, uid, version } => {
            let params = DeleteParams {
                preconditions: Some(Preconditions {
                    uid: Some(uid.to_owned()),
                    resource_version: Some(version.to_owned()),
                }),
                ..DeleteParams::default()
            };
            if let Err(error) = pods.delete(name, &params).await {
                let reason = match &error {
                    kube::Error::Api(response) => Some(response.reason.as_str()),
                    _ => None,
                };
                if export_delete_not_found(reason) {
                    return Ok(());
                }
                return Err(ExportReleaseError::Delete(error));
            }
        }
    }
    let current = read_current.await.map_err(ExportReleaseError::Observe)?;
    let observed = current.as_ref().map(|pod| pod.metadata.uid.as_deref());
    if export_release_complete(actual.uid, observed) {
        Ok(())
    } else {
        Err(ExportReleaseError::Pending)
    }
}
