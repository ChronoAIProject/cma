use cma_sandbox_domain::lease::lease_facts;
use crate::receiver::{provider_object_frame, receiver_quiescence_frame, receiver_resource_frame};

verus! {

pub open spec fn resource_identifier(context: &OperationContext, result: &str) -> bool {
    match &context.resource {
        OperationResource::Sandbox => result@ == context.sandbox_id.0@,
        OperationResource::Workspace { id } => result@ == id@,
        OperationResource::Agent(id) => result@ == id@,
    }
}

pub open spec fn rollback_resource_is(raw: &OperationResource, resource: RollbackResource) -> bool {
    &&& (raw is Sandbox <==> resource is Sandbox)
    &&& (raw is Agent <==> resource is Agent)
    &&& (raw is Workspace <==> resource is Workspace)
}

pub open spec fn operation_resource_frame(raw: &OperationResource) -> (int, Seq<char>) {
    match raw {
        OperationResource::Sandbox => (0int, Seq::empty()),
        OperationResource::Workspace { id } => (1int, id@),
        OperationResource::Agent(id) => (2int, id@),
    }
}

pub open spec fn provider_version_fields(record: &ProviderObjectVersion, fields: (&str, &str)) -> bool {
    fields.0@ == record.uid@ && fields.1@ == record.resource_version@
}

pub open spec fn stored_object_frame(version: &Option<ProviderObjectVersion>) -> Option<(Seq<char>, Seq<char>)> {
    match version {
        Some(record) => Some((record.uid@, record.resource_version@)),
        None => None,
    }
}

pub open spec fn provider_projection(raw: &Option<ProviderObjectVersion>, observed: Option<(&str, &str)>) -> bool {
    stored_object_frame(raw) == provider_object_frame(observed)
}

pub open spec fn target_frame(raw: &QuiescenceTarget) ->
    (int, Seq<char>, Seq<char>, Seq<char>, u64, Option<(Seq<char>, Seq<char>)>, Option<(Seq<char>, Seq<char>)>) {
    match raw {
        QuiescenceTarget::Allocation { allocation_id, claim, controller } =>
            (0int, allocation_id@, Seq::empty(), Seq::empty(), 0, stored_object_frame(claim), stored_object_frame(controller)),
        QuiescenceTarget::AgentSlot { runtime_id, boot_id, slot, authority_fence } =>
            (1int, runtime_id@, boot_id@, slot@, *authority_fence, None, None),
        QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity } =>
            (2int, runtime_id@, boot_id@, home_identity@, 0, None, None),
    }
}

pub open spec fn receiver_projection(raw: &OperationContext, view: ReceiverClaim<'_>) -> bool {
    &&& view.sandbox@ == raw.sandbox_id.0@
    &&& receiver_resource_frame(view.resource) == operation_resource_frame(&raw.resource)
    &&& receiver_quiescence_frame(view.target) == target_frame(&raw.quiescence_target)
    &&& view.lease == &raw.lease
    &&& view.epoch == raw.owner_epoch
    &&& view.generation == raw.runtime_generation
    &&& view.attempt == raw.attempt
}

pub open spec fn context_renews_result(now: &OperationContext, prior: &OperationContext, renews: bool) -> bool {
    let old = lease_facts(&prior.lease);
    let new = lease_facts(&now.lease);
    let custody = (new.0, new.1, new.2, new.3, new.4, new.6, new.7)
        == (old.0, old.1, old.2, old.3, old.4, old.6, old.7);
    renews <==> custody && new.5 >= old.5
        && now.sandbox_id.0@ == prior.sandbox_id.0@
        && operation_resource_frame(&now.resource) == operation_resource_frame(&prior.resource)
        && target_frame(&now.quiescence_target) == target_frame(&prior.quiescence_target)
        && now.owner_epoch == prior.owner_epoch
        && now.runtime_generation == prior.runtime_generation
        && now.attempt == prior.attempt
}

pub open spec fn quiescence_action_is(target: &QuiescenceTarget, action: &str) -> bool {
    &&& (target is Allocation ==> action == "rollback.fence_allocation")
    &&& (target is AgentSlot ==> action == "rollback.fence_agent_slot")
    &&& (target is RetainedRuntime ==> action == "rollback.fence_runtime_transition")
}

}
