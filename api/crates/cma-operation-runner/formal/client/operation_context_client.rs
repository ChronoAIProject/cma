verus! {

pub fn check_context_resource_id(context: &OperationContext)
    requires match &context.resource {
        OperationResource::Workspace { id, .. } => id@ == "workspace"@,
        _ => false,
    },
{
    let id = context.resource_id();
    assert(id@ == "workspace"@); // checks resource_identifier with check_context_resource_id in fenced_timeout::operation_context_preserves_identity_custody_and_target_encoding
}

pub fn check_context_rollback_resource(context: &OperationContext)
    requires context.resource is Workspace,
{
    let kind = context.rollback_resource();
    assert(kind is Workspace); // checks rollback_resource_is with check_context_rollback_resource in fenced_timeout::operation_context_preserves_identity_custody_and_target_encoding
}

pub fn check_context_provider_version(record: &ProviderObjectVersion)
    requires record.uid@ == "claim-uid"@,
        record.resource_version@ == "claim-version"@,
{
    let (uid, version) = record.identity();
    assert(uid@ == "claim-uid"@ && version@ == "claim-version"@); // checks provider_version_fields with check_context_provider_version in fenced_timeout::operation_context_preserves_identity_custody_and_target_encoding
}

pub fn check_context_rollback_action(target: &QuiescenceTarget) {
    let retained = target.rollback_action();
    assert(target is RetainedRuntime ==> retained == "rollback.fence_runtime_transition"); // checks quiescence_action_is with check_context_rollback_action in fenced_timeout::operation_context_preserves_identity_custody_and_target_encoding
    assert(target is Allocation ==> retained == "rollback.fence_allocation");
    assert(target is AgentSlot ==> retained == "rollback.fence_agent_slot");
}

pub fn check_context_receiver_projection(context: &OperationContext)
    requires context.owner_epoch == 3, context.runtime_generation == 5, context.attempt == 7,
{
    let frame = context.receiver_claim();
    assert((frame.epoch, frame.generation, frame.attempt) == (3u64, 5u64, 7u32)); // checks receiver_projection with check_context_receiver_projection in fenced_timeout::operation_context_preserves_identity_custody_and_target_encoding
    assert(frame.lease == &context.lease && frame.sandbox@ == context.sandbox_id.0@);
    assert(match (&context.resource, frame.resource) {
        (OperationResource::Sandbox, ReceiverResource::Sandbox) => true,
        (OperationResource::Workspace { id, .. }, ReceiverResource::Workspace(frame_id))
        | (OperationResource::Agent(id), ReceiverResource::Agent(frame_id)) => id@ == frame_id@,
        _ => false,
    });
    assert(context.quiescence_target is AgentSlot ==> frame.target is AgentSlot);
}

pub fn check_context_renewal(later: &OperationContext, earlier: &OperationContext)
    requires later.owner_epoch == 3, earlier.owner_epoch == 4,
{
    let renewal = later.renews_receiver_operation(earlier);
    assert(!renewal); // checks context_renews_result with check_context_renewal in fenced_timeout::operation_context_preserves_identity_custody_and_target_encoding
    let replay = earlier.renews_receiver_operation(earlier);
    assert(replay);
}

}
