verus! {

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
