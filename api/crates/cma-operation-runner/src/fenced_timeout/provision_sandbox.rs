//! Order the effects of one admitted cold Create.

use std::future::Future;

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

use super::provision_sandbox_rules::{
    provision_clone_depth, provision_forward_action, provision_rollback_dispatch,
    provision_rollback_entry, ProvisionCredentialSource, ProvisionForwardAction,
    ProvisionForwardObservation, ProvisionRollbackAction as Action,
    ProvisionRollbackObservation as Observation,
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

// formal: blocked — Execute the selected cold Create action using the corresponding port. | RPITIT futures | provision_forward_action maps every observation to the next effect or exact error. provision_clone_depth selects the original plan setting. | fenced_timeout::provision_sandbox::provision_carries_admitted_plan_into_bootstrap
pub async fn execute_provision_sandbox<P: ProvisionSandboxPort>(
    port: &mut P,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> Result<P::Receipt, P::Error> {
    use ProvisionForwardAction as Action;
    use ProvisionForwardObservation as Observation;

    let mut observed = Observation::Start(kind, phase);
    loop {
        observed = match provision_forward_action(observed) {
            Action::Admit => Observation::Admitted(port.admitted().await),
            Action::RefuseCustody => return Err(port.lost_custody()),
            Action::ReturnError(error) => return Err(error),
            Action::ReadRoster(parent, workspace) => {
                let roster = port.pinned_roster(&workspace).await;
                Observation::Roster(parent, workspace, roster)
            }
            Action::BuildPlan(parent, workspace) => {
                let (admitted, configured) = port.clone_depth(&parent);
                let plan = port.plan(
                    &workspace.workspace,
                    provision_clone_depth(admitted, configured),
                );
                Observation::Plan(parent, workspace, plan)
            }
            Action::Bind(parent, workspace, plan) => {
                let bound = port.bind(&parent).await;
                Observation::Bound(parent, workspace, plan, bound)
            }
            Action::ReadCredentialSource(parent, workspace, bootstrap) => {
                let source = port.credential_source(&parent);
                Observation::CredentialSource(parent, workspace, bootstrap, source)
            }
            Action::IssueManaged(parent, workspace, bootstrap) => {
                let material = port.issue_managed(&parent).await;
                Observation::Credential(workspace, bootstrap, material)
            }
            Action::ReadProvided(parent, workspace, bootstrap) => {
                let material = port.read_provided(&parent).await;
                Observation::Credential(workspace, bootstrap, material)
            }
            Action::Bootstrap(workspace, bootstrap, material) => {
                port.runtime_and_credential_ready();
                let response = port
                    .bootstrap(bootstrap.plan, material, bootstrap.freshly_bound)
                    .await;
                Observation::Bootstrapped(workspace, response)
            }
            Action::Finish(workspace, response) => {
                port.bootstrap_confirmed();
                return Ok(port.receipt(response, workspace.workspace, workspace.roster));
            }
        };
    }
}

/// A fenced cold allocation is either locally resolved or carries its exact provider reply.
#[derive(Debug, PartialEq, Eq)]
pub enum ProvisionRollbackFinality<Checkpoint> {
    Local,
    Provider(Checkpoint),
}

/// Store and provider observations for one rollback sweep of a cold allocation.
pub trait ProvisionRollbackPort: Sync {
    type Detached: Send;
    type Guard: Send;
    type Checkpoint: Send;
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
    ) -> impl Future<Output = Result<Option<Self::Checkpoint>, Self::Error>> + Send;
    fn fence_guard(&self, guard: Self::Guard) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn fence_provider(
        &self,
    ) -> impl Future<Output = Result<Option<Self::Checkpoint>, Self::Error>> + Send;
}

// formal: blocked — Await each permitted cold rollback effect and carry the exact provider reply. | RPITIT futures | provision_rollback_entry and provision_rollback_dispatch choose the effect. The original provider reply is returned only after the required placement check. | fenced_timeout::provision_sandbox::provision_rollback_keeps_read_order_and_exclusive_fence
pub async fn fence_provision_allocation<P: ProvisionRollbackPort>(
    port: &P,
    kind: MajorOpKind,
) -> Result<Option<ProvisionRollbackFinality<P::Checkpoint>>, P::Error> {
    use ProvisionRollbackFinality::{Local, Provider};

    if !provision_rollback_entry(kind) {
        return Ok(None);
    }

    let mut observed = Observation::Journal(port.journaled().await?);
    loop {
        observed = match provision_rollback_dispatch(observed) {
            Action::ReadInitialDetached => {
                Observation::InitialDetached(port.detached().await?.is_some())
            }
            Action::ReadInitialGuard => Observation::InitialGuard(port.guard().await?.is_some()),
            Action::ConfirmLocal => return Ok(port.confirm_local().await?.then_some(Local)),
            Action::CheckPlacement => Observation::Placement(port.placement_current()),
            Action::ConfirmUnsent => Observation::Unsent(port.confirm_unsent().await?),
            Action::ReadDetached => Observation::Detached(port.detached().await?),
            Action::ReadGuard => Observation::Guard(port.guard().await?),
            Action::Finish(confirmed) => return Ok(confirmed.then_some(Local)),
            Action::FenceDetached(authority) => {
                return Ok(port.fence_detached(authority).await?.map(Provider));
            }
            Action::FenceGuard(authority) => {
                Observation::Fenced(port.fence_guard(authority).await?)
            }
            Action::FenceProvider => {
                let checkpoint = port.fence_provider().await?;
                let action = provision_rollback_dispatch::<P::Detached, P::Guard>(
                    Observation::Fenced(checkpoint.is_some()),
                );
                return Ok(match action {
                    Action::RecheckPlacement if port.placement_current() => checkpoint.map(Provider),
                    _ => None,
                });
            }
            Action::RecheckPlacement => return Ok(port.placement_current().then_some(Local)),
        };
    }
}
