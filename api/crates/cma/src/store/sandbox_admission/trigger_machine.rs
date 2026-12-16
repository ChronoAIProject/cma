//! Bind the Machine release to a verified, frozen Trigger Launch.
use super::{AdmissionError, MongoSandboxStore, Sandbox, SandboxOrigin, SandboxStoreError};
use crate::store::warm_pools_v2::selection;
use layer2_core::{
    released_runtime::ReleasedLane,
    sandbox::{task_experience::TaskExperienceCapability, SandboxRuntimeImageOrigin},
    warm_pool::WarmPoolLane,
};
use mongodb::{ClientSession, Database};

pub(super) async fn admit(
    store: &MongoSandboxStore,
    db: &Database,
    sandbox: &mut Sandbox,
    session: &mut ClientSession,
) -> Result<(), AdmissionError> {
    if !matches!(sandbox.origin, SandboxOrigin::Trigger { .. })
        || !store
            .writer_policy
            .allows(&sandbox.owner, TaskExperienceCapability::DesktopEnable)
        || sandbox.profile.content.runtime_image.is_some()
        || !sandbox.profile.content.environment_variables.is_empty()
        || sandbox.lifecycle.runtime_image_origin.is_some()
        || sandbox.lifecycle.custom_runtime.is_some()
    {
        return Err(AdmissionError::Domain(
            SandboxStoreError::SandboxOriginConflict,
        ));
    }
    let selected = selection::read_in(db, WarmPoolLane::Machine, Some(session))
        .await
        .map_err(|_| unavailable())?;
    let image = if let Some(pool) = selected {
        if !pool
            .fence_prepared_in(db, session)
            .await
            .map_err(AdmissionError::Driver)?
        {
            return Err(unavailable());
        }
        pool.image
    } else {
        let release = store.released_runtime();
        store
            .fence_released_admission(&release, ReleasedLane::Machine, session)
            .await
            .map_err(AdmissionError::Domain)?;
        release.machine.ok_or_else(unavailable)?
    };
    if !crate::agent_lifecycle::valid_immutable_image(&image) {
        return Err(unavailable());
    }
    crate::store::work_schema::floor::retain_managed_machine_origin(store, session)
        .await
        .map_err(AdmissionError::Driver)?;
    sandbox.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
    sandbox.lifecycle.trigger_machine_image = Some(image);
    Ok(())
}

fn unavailable() -> AdmissionError {
    AdmissionError::Domain(SandboxStoreError::Unavailable(
        "Managed Machine release is unavailable".into(),
    ))
}
