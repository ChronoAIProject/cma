use crate::decisions::scan_control_char;

verus! {

pub open spec fn retirement_output_path_rule(absolute: bool, named: bool, allowed: bool) -> bool {
    allowed <==> absolute && named
}

pub open spec fn retirement_output_size_rule(size: usize, maximum: usize, allowed: bool) -> bool {
    allowed <==> size <= maximum
}

pub open spec fn retirement_sandbox_rule(sandbox: &str, allowed: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(sandbox@).len();
    allowed <==> 1 <= bytes <= 256
        && !(exists|index: int| 0 <= index < sandbox@.len() && scan_control_char(#[trigger] sandbox@[index]))
}

pub open spec fn retirement_sandbox_identity_rule(observed: &str, expected: &str, same: bool) -> bool {
    same <==> observed@ == expected@
}

pub open spec fn retirement_agent_rule(quarantined: bool, allowed: bool) -> bool {
    allowed <==> !quarantined
}

pub open spec fn retirement_sandbox_query_rule(sandbox: &str, plan: RetirementSandboxQuery<'_>) -> bool {
    &&& plan.collection@ == "sandboxes"@
    &&& plan.key@ == "_id"@
    &&& plan.value@ == sandbox@
    &&& plan.max_seconds == 10
}

pub open spec fn retirement_parent_matches(
    parent: Option<RetirementParent<'_>>, ids: &[String], key: &str, retained_key: &str,
) -> bool {
    match parent {
        Some(parent) => parent.ids@ == ids@ && parent.keys[0]@ == key@ && parent.keys[1]@ == retained_key@,
        None => false,
    }
}

pub open spec fn retirement_child_query_rule(
    sandbox: &str, scope: RetirementScope<'_>, capacity: u32, plan: RetirementChildQuery<'_>,
) -> bool {
    &&& plan.sandbox_keys[0]@ == "sandbox_id"@
    &&& plan.sandbox_keys[1]@ == "record.sandbox_id"@
    &&& plan.sandbox@ == sandbox@
    &&& plan.sort_key@ == "_id"@
    &&& plan.sort_direction == 1
    &&& plan.limit as int == capacity as int + 1
    &&& plan.max_seconds == 10
    &&& match scope {
        RetirementScope::Workspaces => plan.collection@ == "workspaces"@ && plan.parent is None,
        RetirementScope::Worktrees(ids) => plan.collection@ == "worktrees"@
            && retirement_parent_matches(plan.parent, ids, "workspace_id", "record.workspace_id"),
        RetirementScope::Agents(ids) => plan.collection@ == "agents"@
            && retirement_parent_matches(plan.parent, ids, "worktree_id", "record.worktree_id"),
    }
}

pub open spec fn retirement_effects_rule(plan: RetirementEffects) -> bool {
    &&& plan.create_new
    &&& plan.output_mode == 0o600
    &&& plan.observation_timeout_secs == 60
    &&& plan.writes[0] is Bytes
    &&& plan.writes[1] is FileSync
    &&& plan.writes[2] is DirectorySync
    &&& plan.incomplete_length == 0
}

pub open spec fn retirement_summary_rule<T>(
    digest: T, source_digest: T, agents: u64, worktrees: u64,
    deleted_agents: usize, removed_worktrees: usize, result: RetirementSummary<T>,
) -> bool {
    &&& result.format@ == "runtime-ledger-retirement-observation-summary-v1"@
    &&& result.digest == digest
    &&& result.source_digest == source_digest
    &&& result.agents == agents
    &&& result.worktrees == worktrees
    &&& result.deleted_agents == deleted_agents
    &&& result.removed_worktrees == removed_worktrees
    &&& !result.apply_authority
    &&& !result.quiescence_verified
}

pub open spec fn retirement_evidence_start_rule<T>(digest: T, evidence: (T, usize)) -> bool {
    evidence.0 == digest && evidence.1 == 0
}

}
