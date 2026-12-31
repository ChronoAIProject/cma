verus! {

pub open spec fn archive_lineage_size_rule(identities: usize, allowed: bool) -> bool {
    allowed == (identities <= 100_000)
}

pub open spec fn archive_lineage_sandbox_rule(stored: &str, sandbox: &str, same: bool) -> bool {
    same == (stored@ == sandbox@)
}

pub open spec fn archive_lineage_agent_rule(agent: LineageAgent, required: bool, step: LineageStep) -> bool {
    &&& (step == LineageStep::Take <==> agent == LineageAgent::Text)
    &&& (step == LineageStep::Skip <==>
            !required && (agent == LineageAgent::Missing || agent == LineageAgent::Null))
}

pub open spec fn archive_lineage_creation_rule(sequence: u64, workspace: bool, worktree: bool, binds: bool) -> bool {
    binds == (sequence == 1 && workspace && worktree)
}

}
