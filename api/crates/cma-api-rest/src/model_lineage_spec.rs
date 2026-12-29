verus! {

pub open spec fn lineage_identity(lineage: ModelLineage) -> Seq<Seq<char>> {
    seq![lineage.agent@, lineage.agent_created@, lineage.worktree@, lineage.creation_worktree@,
         lineage.workspace@, lineage.workspace_created@, lineage.sandbox@, lineage.sandbox_created@,
         lineage.owner@]
}

pub open spec fn model_lineage_rule(
    before: ModelLineage, after: ModelLineage, unchanged_credentials: bool, result: bool,
) -> bool {
    (result <==> unchanged_credentials && lineage_identity(before) == lineage_identity(after))
}


pub open spec fn availability_rule(
    deleted: bool, retiring: bool, live_agent: bool, active_sandbox: bool, capturing: bool,
    result: ModelAvailability,
) -> bool {
    let readable = !deleted && !retiring;
    let suspended = !live_agent || !active_sandbox || capturing;
    &&& ((result is Hidden) <==> !readable)
    &&& ((result is ReadOnly) <==> readable && suspended)
    &&& ((result is Probe) <==> readable && !suspended)
}

}
