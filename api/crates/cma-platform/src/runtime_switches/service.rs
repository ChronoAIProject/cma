use std::{sync::Arc, time::Instant};

use cma_runtime_policy::{
    ContractError, OperationPolicy, Projection, Revision, RuntimePolicyReader, SnapshotCell,
    SourceMode, SwitchValues,
};
use uuid::Uuid;

use crate::rules::{
    admit_switch_history, admit_switch_write, require_switch_capability,
    switch_read_install_outcome, switch_read_overrides,
};
use crate::{Caller, Capability};

use super::{
    AuthorizedChange, ChangeCommand, ChangeId, ChangeReceipt, RuntimeSwitchStore, SwitchFailure,
};

pub struct RuntimeSwitchService {
    store: Arc<dyn RuntimeSwitchStore>,
    cell: Arc<SnapshotCell>,
    writes_enabled: bool,
}

pub struct SwitchStatus {
    pub policy: OperationPolicy,
    /// Available when the authority and installed snapshot agree on version.
    pub overrides: Option<SwitchValues>,
    pub editable: bool,
}

impl RuntimeSwitchService {
    // formal: no decision — Store the supplied store and snapshot cell with the initial write flag cleared.
    pub fn new(store: Arc<dyn RuntimeSwitchStore>, cell: Arc<SnapshotCell>) -> Self {
        Self {
            store,
            cell,
            writes_enabled: false,
        }
    }

    // formal: no decision — Store the supplied runtime switch write flag.
    pub fn with_writes_enabled(mut self, enabled: bool) -> Self {
        self.writes_enabled = enabled;
        self
    }

    pub async fn read(&self, caller: &Caller) -> Result<SwitchStatus, SwitchFailure> {
        require(caller, Capability::ConfigurePlatform)?;
        let installed = self.cell.for_operation(Instant::now());
        if installed.source() == SourceMode::Environment {
            return Ok(SwitchStatus {
                policy: installed,
                overrides: None,
                editable: false,
            });
        }
        let started = Instant::now();
        let stored = self.store.read().await.inspect_err(|_| {
            self.cell.mark_stale_since(started);
        })?;
        let now = Instant::now();
        let snapshot = stored.snapshot().map_err(|error| {
            tracing::warn!(%error, "authority returned incompatible runtime switch settings");
            self.cell.mark_stale_since(started);
            SwitchFailure::Malformed
        })?;
        let installation = self
            .cell
            .install(snapshot, now, now.saturating_duration_since(started));
        let older_revision = matches!(&installation, Err(ContractError::OlderRevision));
        if let Err(error) = switch_read_install_outcome(installation, older_revision) {
            tracing::warn!(%error, "runtime switch authority differs from installed policy");
            self.cell.mark_stale_since(started);
            return Err(SwitchFailure::Malformed);
        }
        let policy = self.cell.for_operation(now);
        let (overrides, editable) = switch_read_overrides(
            policy.version() == Some(&stored.version),
            self.writes_enabled,
            stored.overrides,
        );
        Ok(SwitchStatus {
            editable,
            policy,
            overrides,
        })
    }

    pub async fn change(
        &self,
        caller: &Caller,
        command: ChangeCommand,
    ) -> Result<ChangeReceipt, SwitchFailure> {
        require(caller, Capability::ConfigurePlatform)?;
        let command = command.validate()?;
        let platform_source = self
            .writes_enabled
            .then(|| self.cell.for_operation(Instant::now()).source() == SourceMode::Platform);
        admit_switch_write(platform_source, SwitchFailure::WritesDisabled)?;
        let result = self
            .store
            .change(AuthorizedChange {
                command,
                actor: caller.subject.clone(),
            })
            .await?;
        if let Some(confirmed) = result.installation {
            let now = Instant::now();
            match self.cell.install(
                confirmed.snapshot,
                now,
                now.saturating_duration_since(confirmed.observed_since),
            ) {
                Ok(_) | Err(ContractError::OlderRevision) => {}
                Err(error) => {
                    tracing::warn!(%error, "committed runtime switch change could not install locally")
                }
            }
        }
        tracing::debug!(revision = %result.receipt.version.revision, "runtime switch receipt confirmed");
        Ok(result.receipt)
    }

    pub async fn receipt(
        &self,
        caller: &Caller,
        id: ChangeId,
    ) -> Result<Option<ChangeReceipt>, SwitchFailure> {
        require(caller, Capability::ConfigurePlatform)?;
        self.store.receipt(id.validate()?).await
    }

    // Open proof — Bind caller capabilities, the epoch, and the cursor to the exact store request.
    pub async fn history(
        &self,
        caller: &Caller,
        epoch: Uuid,
        after: Revision,
        limit: u32,
    ) -> Result<Vec<ChangeReceipt>, SwitchFailure> {
        admit_switch_history(
            caller.authorization.allows(Capability::ConfigurePlatform),
            caller.authorization.allows(Capability::ReadActivityLog),
            epoch.as_u128(),
            limit,
            SwitchFailure::Forbidden,
            SwitchFailure::InvalidChange,
        )?;
        self.store.history(epoch, after, limit).await
    }

    pub fn event_gateway_projection(&self, now: Instant) -> Result<Projection, SwitchFailure> {
        self.cell
            .event_gateway_projection(now)
            .ok_or(SwitchFailure::Uninitialized)
    }
}

fn require(caller: &Caller, capability: Capability) -> Result<(), SwitchFailure> {
    require_switch_capability(
        caller.authorization.allows(capability),
        SwitchFailure::Forbidden,
    )
}
