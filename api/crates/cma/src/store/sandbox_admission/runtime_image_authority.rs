//! Fix the exact image in the transaction that accepts ownership.
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::runtime_image_authority::RuntimeImageAuthorityOrigin;
use mongodb::ClientSession;

use super::{canary::ImageAdmission, AdmissionError, MongoSandboxStore, Sandbox, SandboxAdmission};
use crate::store::{agent_lifecycle_operations::released, work_schema::floor};
use layer2_core::sandbox::SandboxStoreError;

pub(super) async fn record(
    store: &MongoSandboxStore,
    admission: &SandboxAdmission,
    image_admission: &ImageAdmission,
    sandbox: &mut Sandbox,
    session: &mut ClientSession,
) -> Result<(), AdmissionError> {
    if sandbox.runtime_image_authority().is_some() {
        return Err(AdmissionError::Domain(
            SandboxStoreError::InvalidTransaction(
                "Sandbox admission must determine its own runtime image authority",
            ),
        ));
    }
    if !store.runtime_image_authority_enabled {
        return Ok(());
    }
    let database = store.client.database(&store.sandboxes.namespace().db);
    let (origin, image) = if matches!(image_admission, ImageAdmission::Canary(_)) {
        (
            RuntimeImageAuthorityOrigin::ApprovedCanary,
            sandbox
                .profile
                .content
                .runtime_image
                .clone()
                .ok_or_else(unavailable)?,
        )
    } else if let Some((lane, image)) = released::admitted_creation_release(
        &database,
        sandbox,
        admission.lifecycle_lease(),
        session,
    )
    .await
    .map_err(AdmissionError::Domain)?
    {
        (RuntimeImageAuthorityOrigin::Managed { lane }, image)
    } else if let Some(image) = sandbox.profile.content.runtime_image.clone() {
        (RuntimeImageAuthorityOrigin::UserSelected, image)
    } else {
        let lane = ReleasedLane::Agent;
        let release = store.released_runtime();
        if store.default_pool_holds.image(&release.agent) {
            return Err(unavailable());
        }
        store
            .fence_released_admission(&release, lane, session)
            .await
            .map_err(AdmissionError::Domain)?;
        (RuntimeImageAuthorityOrigin::Managed { lane }, release.agent)
    };
    sandbox
        .record_assigned_runtime_image(image, origin)
        .map_err(|_| unavailable())?;
    floor::retain_runtime_image_authority(&database, session)
        .await
        .map_err(|error| {
            if super::is_duplicate_key(&error) {
                AdmissionError::Retry(error)
            } else {
                AdmissionError::Driver(error)
            }
        })?;
    Ok(())
}

fn unavailable() -> AdmissionError {
    AdmissionError::Domain(SandboxStoreError::Unavailable(
        "Sandbox creation requires an exact authorized runtime image".into(),
    ))
}
