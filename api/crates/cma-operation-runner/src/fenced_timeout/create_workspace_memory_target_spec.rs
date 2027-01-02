verus! {

use super::create_workspace_runtime::workspace_bootstrap_eligible;

pub open spec fn memory_workspace_receiver_result<H>(policy: WorkspaceParentPolicy<'_>, runtime: Option<MemoryRuntimeBinding<'_>>, home: Option<H>, result: Option<MemoryReceiver<'_,H>>) -> bool {
    let parent = policy.parent;
    let child = policy.child;
    let authority = parent.sandbox_id@ == child.sandbox_id@ && parent.owner@ == child.owner@
        && parent.credential_delivered && !policy.capturing && !policy.archive_pending
        && (parent.status is Active || workspace_bootstrap_eligible(policy,BootstrapUse::Prepare));
    let bound = runtime matches Some(binding) && (binding.generation matches Some(generation) && generation > 0 && generation == policy.runtime.high_water)
        && (binding.boot matches Some(boot) && boot@.len() > 0);
    &&& (result is Some <==> authority && bound && home is Some)
    &&& (result matches Some(receiver) ==> runtime matches Some(binding)
        && receiver.runtime@ == binding.runtime@ && binding.generation == Some(receiver.generation)
        && (binding.boot matches Some(boot) && boot@ == receiver.boot@) && home == Some(receiver.home))
}

pub open spec fn memory_workspace_receiver_identity_result<I,E>(receiver: MemoryReceiver<'_,Option<Result<I,E>>>, result: Result<MemoryReceiver<'_,I>,MemoryWorkspaceCustodyError<E>>) -> bool {
    &&& (result == Err(MemoryWorkspaceCustodyError::Conflict) <==> receiver.home is None)
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(_)) <==> receiver.home matches Some(Err(_)))
    &&& (result matches Err(MemoryWorkspaceCustodyError::Observation(error)) ==> receiver.home == Some(Err(error)))
    &&& (result is Ok <==> receiver.home matches Some(Ok(_)))
    &&& (result matches Ok(target) ==> (target.runtime@,target.generation,target.boot@) == (receiver.runtime@,receiver.generation,receiver.boot@)
        && receiver.home == Some(Ok(target.home)))
}

}
