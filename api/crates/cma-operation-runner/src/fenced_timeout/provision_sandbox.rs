//! Order the effects of one admitted cold Create.

use std::future::Future;

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

use super::provision_sandbox_rules::{
    provision_clone_depth, provision_rollback_dispatch, provision_rollback_entry,
    provision_sandbox_executes, provision_uses_issuer, ProvisionCredentialSource,
    ProvisionRollbackAction as Action, ProvisionRollbackObservation as Observation,
};

/// Concrete storage, runtime and credential effects of an admitted ProvisionSandbox.
pub trait ProvisionSandboxPort: Sync {
    type Parent: Send + Sync;
    type Workspace: Send + Sync;
    type Roster: Send;
    type Plan: Send;
    type Material: Send;
    type Bootstrapped: Send;
    type Receipt: Send;
    type Error: Send;

    fn lost_custody(&self) -> Self::Error;
    fn admitted(
        &self,
    ) -> impl Future<Output = Result<(Self::Parent, Self::Workspace), Self::Error>> + Send;
    fn pinned_roster(
        &self,
        workspace: &Self::Workspace,
    ) -> impl Future<Output = Result<Self::Roster, Self::Error>> + Send;
    fn clone_depth(&self, parent: &Self::Parent) -> (Option<u32>, u32);
    fn plan(
        &self,
        workspace: &Self::Workspace,
        clone_depth: u32,
    ) -> Result<Self::Plan, Self::Error>;
    fn bind(
        &self,
        parent: &Self::Parent,
    ) -> impl Future<Output = Result<Option<Self::Parent>, Self::Error>> + Send;
    fn credential_source(&self, parent: &Self::Parent) -> ProvisionCredentialSource;
    fn issue_managed(
        &self,
        parent: &Self::Parent,
    ) -> impl Future<Output = Result<Self::Material, Self::Error>> + Send;
    fn read_provided(
        &self,
        parent: &Self::Parent,
    ) -> impl Future<Output = Result<Self::Material, Self::Error>> + Send;
    fn bootstrap(
        &self,
        plan: Self::Plan,
        material: Self::Material,
        freshly_bound: Option<Self::Parent>,
    ) -> impl Future<Output = Result<Self::Bootstrapped, Self::Error>> + Send;
    fn runtime_and_credential_ready(&mut self);
    fn bootstrap_confirmed(&mut self);
    fn receipt(
        &self,
        bootstrapped: Self::Bootstrapped,
        workspace: Self::Workspace,
        roster: Self::Roster,
    ) -> Self::Receipt;
}

// formal: blocked — Sequence the async storage, credential and runtime ports. | RPITIT futures | provision_sandbox_executes gates admission, provision_clone_depth selects the saved setting, and provision_uses_issuer selects material only after the bind succeeds. | fenced_timeout::provision_sandbox::provision_binds_before_acquiring_credentials
pub async fn execute_provision_sandbox<P: ProvisionSandboxPort>(
    port: &mut P,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> Result<P::Receipt, P::Error> {
    if !provision_sandbox_executes(kind, phase) {
        return Err(port.lost_custody());
    }
    let (parent, workspace) = port.admitted().await?;
    let roster = port.pinned_roster(&workspace).await?;
    let (admitted, configured) = port.clone_depth(&parent);
    let plan = port.plan(&workspace, provision_clone_depth(admitted, configured))?;
    let freshly_bound = port.bind(&parent).await?;
    let material = if provision_uses_issuer(port.credential_source(&parent)) {
        port.issue_managed(&parent).await?
    } else {
        port.read_provided(&parent).await?
    };
    port.runtime_and_credential_ready();
    let bootstrapped = port.bootstrap(plan, material, freshly_bound).await?;
    port.bootstrap_confirmed();
    Ok(port.receipt(bootstrapped, workspace, roster))
}

/// Store and provider observations for one rollback sweep of a cold allocation.
pub trait ProvisionRollbackPort: Sync {
    type Detached: Send;
    type Guard: Send;
    type Error: Send;

    fn journaled(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn detached(&self) -> impl Future<Output = Result<Option<Self::Detached>, Self::Error>> + Send;
    fn guard(&self) -> impl Future<Output = Result<Option<Self::Guard>, Self::Error>> + Send;
    fn confirm_local(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn placement_current(&self) -> bool;
    fn confirm_unsent(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn fence_detached(
        &self,
        detached: Self::Detached,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn fence_guard(
        &self,
        guard: Self::Guard,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn fence_provider(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
}

// formal: blocked — Await one effect at a time through the storage and provider ports. | RPITIT futures | provision_rollback_entry and provision_rollback_dispatch select the effect, preserve detached or guarded authority and require positive finality before rechecking placement. | fenced_timeout::provision_sandbox::provision_rollback_keeps_read_order_and_exclusive_fence
pub async fn fence_provision_allocation<P: ProvisionRollbackPort>(
    port: &P,
    kind: MajorOpKind,
) -> Result<bool, P::Error> {
    if !provision_rollback_entry(kind) {
        return Ok(false);
    }

    let mut observed = Observation::Journal(port.journaled().await?);
    loop {
        observed = match provision_rollback_dispatch(observed) {
            Action::ReadInitialDetached => {
                Observation::InitialDetached(port.detached().await?.is_some())
            }
            Action::ReadInitialGuard => Observation::InitialGuard(port.guard().await?.is_some()),
            Action::ConfirmLocal => return port.confirm_local().await,
            Action::CheckPlacement => Observation::Placement(port.placement_current()),
            Action::ConfirmUnsent => Observation::Unsent(port.confirm_unsent().await?),
            Action::ReadDetached => Observation::Detached(port.detached().await?),
            Action::ReadGuard => Observation::Guard(port.guard().await?),
            Action::Finish(confirmed) => return Ok(confirmed),
            Action::FenceDetached(authority) => return port.fence_detached(authority).await,
            Action::FenceGuard(authority) => {
                Observation::Fenced(port.fence_guard(authority).await?)
            }
            Action::FenceProvider => Observation::Fenced(port.fence_provider().await?),
            Action::RecheckPlacement => return Ok(port.placement_current()),
        };
    }
}
