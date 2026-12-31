verus! {

pub open spec fn observed_runtime_deliverable_result(
    resource: DeliverableResource, route: Option<RuntimeDeliverableRoute<String>>,
) -> bool {
    match (resource, route) {
        (DeliverableResource::LiveFile { path }, Some(RuntimeDeliverableRoute::File(actual))) => actual@ == path@,
        (DeliverableResource::AgentArtifact { id }, Some(RuntimeDeliverableRoute::Artifact(actual))) => actual@ == id@,
        (DeliverableResource::Document { .. }, None) => true,
        _ => false,
    }
}

pub open spec fn runtime_deliverable_route_result<T>(
    resource: RuntimeDeliverable<T>, result: Option<RuntimeDeliverableRoute<T>>,
) -> bool {
    match result {
        Some(RuntimeDeliverableRoute::File(path)) => resource == RuntimeDeliverable::File(path),
        Some(RuntimeDeliverableRoute::Artifact(id)) => resource == RuntimeDeliverable::Artifact(id),
        None => resource is Document,
    }
}

pub open spec fn runtime_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(text) => Some(text@), None => None }
}

pub open spec fn runtime_binding_key(binding: Option<DeliverableRuntimeBinding<'_>>)
    -> Option<(Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>)> {
    match binding {
        Some(binding) => Some((runtime_text(binding.boot_id), binding.runtime_id@,
            binding.runtime_version@, binding.provision_generation, binding.bound_at@)),
        None => None,
    }
}

pub open spec fn runtime_ancestry_key(identity: DeliverableRuntimeIdentity<'_>)
    -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>) {
    (identity.sandbox_id@, identity.sandbox_created_at@, identity.workspace_id@, identity.worktree_id@,
        identity.agent_created_at@, identity.creation_fingerprint@)
}

pub open spec fn runtime_requester_key(view: RuntimeRequesterView<'_>)
    -> ((Seq<char>, Seq<char>, Seq<char>, Seq<char>),
        Option<(Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>)>) {
    ((view.agent@, view.owner@, view.sandbox@, view.conversation@),
        runtime_binding_key(Some(view.runtime)))
}

#[verifier::prophetic]
pub open spec fn runtime_requester_recheck_result<C: FnOnce() -> bool>(
    first: RuntimeRequesterView<'_>, second: RuntimeRequesterView<'_>,
    creation: C, result: bool,
) -> bool {
    if runtime_requester_key(first) == runtime_requester_key(second) {
        creation.ensures((), result)
    } else {
        !result
    }
}

pub open spec fn deliverable_runtime_authority_result(
    requested: DeliverableRuntimeIdentity<'_>,
    actual: DeliverableRuntimeIdentity<'_>,
    result: bool,
) -> bool {
    let conversation = runtime_text(requested.conversation);
    let runtime = runtime_binding_key(requested.runtime);
    result == (conversation is Some && runtime is Some
        && runtime_ancestry_key(requested) == runtime_ancestry_key(actual)
        && conversation == runtime_text(actual.conversation)
        && runtime == runtime_binding_key(actual.runtime))
}

}
