//! Prepare the Op 8 quiescence event and mutation under the admitted claim.

use layer2_core::sandbox::store::{
    SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
};
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxStoreError, SandboxUnpublishedRecoveryQuiescence,
};

pub use super::update_quiescence_rules::admits_update_quiescence;

// formal: blocked — Apply and emit the exact quiescence under the current numbered update. | Legacy Sandbox lifecycle mutation and receipt types | The aggregate owns lease checks and exact state updates in complete_unpublished_runtime_quiescence. admits_update_quiescence checks the legacy caller's executing claim before collection. | worker_lifecycle::quiescence_mutation_refuses_an_active_sandbox_without_an_update_lease
pub fn prepare_quiescence_mutation(
    sandbox: &Sandbox,
    mut receipt: SandboxUnpublishedRecoveryQuiescence,
    stamp: String,
) -> Result<SandboxLifecycleMutation, SandboxStoreError> {
    let lease = sandbox
        .in_flight_operation()
        .ok_or(SandboxStoreError::Conflict)?;
    receipt.completed_at.clone_from(&stamp);
    let event = SandboxEventKind::RuntimeRecoveryQuiesced {
        receipt: Box::new(receipt.clone()),
    };
    let mut next = sandbox.clone();
    next.complete_unpublished_runtime_quiescence(
        receipt,
        &lease.owner_member,
        lease.op_fence,
        stamp.clone(),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(sandbox),
        sandbox: next,
        agents: Vec::new(),
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: stamp,
        events: vec![event],
    })
}
