//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) enum ImageAdmission {
    Canary(LifecycleLease),
    Ordinary(Option<SandboxRuntimeImageOrigin>),
}

impl ImageAdmission {
    pub(in super::super) async fn record_origin(
        &self,
        store: &MongoSandboxStore,
        sandbox: &mut Sandbox,
        session: &mut ClientSession,
    ) -> Result<(), AdmissionError> {
        if sandbox.lifecycle.runtime_image_origin.is_some()
            || sandbox.lifecycle.trigger_machine_image.is_some()
        {
            return Err(refused());
        }
        if let Self::Ordinary(Some(origin)) = self {
            crate::store::work_schema::floor::retain_runtime_image_origin(store, session)
                .await
                .map_err(AdmissionError::Driver)?;
            sandbox.lifecycle.runtime_image_origin = Some(*origin);
        }
        Ok(())
    }
}

pub(super) fn refused() -> AdmissionError {
    AdmissionError::Domain(SandboxStoreError::SandboxOriginConflict)
}
