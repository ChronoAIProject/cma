//! Authorize one recovery incident against verified process and home evidence.
use super::{
    store_error, Sandbox, SandboxId, SandboxRuntimeUpdateError, SandboxRuntimeUpdateService,
    SandboxStoreError,
};
use crate::sandbox::{AutomaticRuntimeUpdatePolicy, SandboxUnpublishedRecoveryRequest};
use layer3_adapter::recovery_diagnostics::{Observation, Reason, Stage};

impl SandboxRuntimeUpdateService {
    /// Automatic repair is available once per unresolved recovery incident after
    /// ordinary retries stall or park/fail. Managed recovery uses the current
    /// release. Custom recovery reuses the validated migration image authority.
    pub async fn recover_failed_unpublished(
        &self,
        id: &SandboxId,
    ) -> Result<Sandbox, SandboxRuntimeUpdateError> {
        let sandbox = self
            .store
            .get_sandbox(id)
            .await
            .map_err(store_error)?
            .ok_or(SandboxRuntimeUpdateError::NotFound)?;
        let release = self.released.snapshot();
        let latest = sandbox
            .managed_runtime_lane()
            .and_then(|lane| lane.version_in(&release))
            .unwrap_or_default();
        let target = self
            .automatic_recovery_target(&sandbox, latest)
            .ok_or(SandboxRuntimeUpdateError::NotAvailable)?;
        let source = sandbox
            .unpublished_recovery_binding()
            .ok_or(SandboxRuntimeUpdateError::NotAvailable)?;
        let policy = if target == source.runtime_version {
            None
        } else {
            self.store
                .read_automatic_runtime_update_policy()
                .await
                .filter(|policy| policy.enabled_at(&crate::now_rfc3339()))
        };
        let target = if policy.is_none() && target != source.runtime_version {
            if sandbox.automatic_unpublished_recovery_target() != Some(&source.runtime_version) {
                return Err(SandboxRuntimeUpdateError::NotAvailable);
            }
            &source.runtime_version
        } else {
            target
        };
        let released_runtime =
            (sandbox.has_managed_runtime_image() && target == latest).then(|| release.clone());
        self.recover_unpublished(&sandbox, target, true, released_runtime, policy)
            .await
            .map_err(store_error)
    }

    pub fn automatic_recovery_target<'a>(
        &self,
        sandbox: &'a Sandbox,
        latest: &'a str,
    ) -> Option<&'a str> {
        let target = sandbox.automatic_unpublished_recovery_target_for_release(latest)?;
        (!sandbox.has_managed_runtime_image() || self.target_is_qualified(sandbox, target))
            .then_some(target)
    }

    pub(super) async fn recover_unpublished(
        &self,
        sandbox: &Sandbox,
        target: &str,
        automatic: bool,
        released_runtime: Option<layer3_adapter::ReleasedRuntime>,
        automatic_policy: Option<AutomaticRuntimeUpdatePolicy>,
    ) -> Result<Sandbox, SandboxStoreError> {
        let verifier = self
            .recovery
            .as_ref()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "unpublished runtime recovery is unavailable",
            ))?;
        let mut snapshot_observation = Observation::new(Stage::Snapshot);
        let snapshot = observed(
            &mut snapshot_observation,
            self.store
                .unpublished_runtime_recovery_snapshot(&sandbox.id)
                .await,
        )?;
        if snapshot.sandbox != *sandbox {
            snapshot_observation.finish(Reason::StaleChildren);
            return Err(SandboxStoreError::Conflict);
        }
        observed(&mut snapshot_observation, snapshot.validate())?;
        drop(snapshot_observation);
        let proof = verifier.verify(&snapshot).await?;
        let mut admission = Observation::new(Stage::Admission);
        observed(
            &mut admission,
            self.store
                .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
                    snapshot,
                    proof,
                    target_runtime_version: target.into(),
                    released_runtime,
                    automatic_policy,
                    automatic,
                    requested_at: crate::now_rfc3339(),
                })
                .await,
        )
    }
}

fn observed<T>(
    observation: &mut Observation,
    result: Result<T, SandboxStoreError>,
) -> Result<T, SandboxStoreError> {
    observation.finish(match &result {
        Ok(_) => Reason::Success,
        Err(SandboxStoreError::Unavailable(_)) => Reason::Unavailable,
        Err(SandboxStoreError::Conflict) => Reason::StaleChildren,
        Err(SandboxStoreError::Corrupt(_) | SandboxStoreError::SequenceConflict) => {
            Reason::CorruptHistory
        }
        Err(_) => Reason::Ineligible,
    });
    result
}
