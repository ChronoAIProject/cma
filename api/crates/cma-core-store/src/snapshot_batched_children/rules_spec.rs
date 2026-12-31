verus! {

pub open spec fn child_envelope_rule(tag: &str, result: ChildEnvelope) -> bool {
    &&& (result is Workspace <==> tag@ == "workspace"@)
    &&& (result is Worktree <==> tag@ == "worktree"@)
    &&& (result is Agent <==> tag@ == "agent"@)
    &&& (result is Oversized <==> tag@ == "oversized"@)
}

pub open spec fn agent_projection_index_rule(result: usize) -> bool {
    // The match remains first and the envelope-size check follows projection.
    result == 1
}

}
