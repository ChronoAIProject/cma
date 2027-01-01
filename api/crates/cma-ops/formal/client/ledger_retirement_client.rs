use cma_ops::ledger_retirement_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_retirement_output_path(absolute: bool, named: bool) {
    let valid = retirement_output_path(true, true);
    assert(valid); // checks retirement_output_path_rule as retirement-output-path with ledger_retirement_client::check_retirement_output_path in ledger_retirement_boundary::retirement_checks_path_size_and_sandbox_before_effects
    let relative = retirement_output_path(false, true);
    let unnamed = retirement_output_path(true, false);
    assert(!relative && !unnamed);
    let result = retirement_output_path(absolute, named);
    assert(result <==> absolute && named);
}

pub fn check_retirement_output_size(size: usize, maximum: usize) {
    let fits = retirement_output_size(4, 4);
    assert(fits); // checks retirement_output_size_rule as retirement-output-size with ledger_retirement_client::check_retirement_output_size in ledger_retirement_boundary::retirement_checks_path_size_and_sandbox_before_effects
    let over = retirement_output_size(5, 4);
    assert(!over);
    let allowed = retirement_output_size(size, maximum);
    assert(allowed <==> size <= maximum);
}

pub fn check_retirement_sandbox(sandbox: &str) {
    proof! { reveal_strlit(""); }
    let empty = retirement_sandbox("");
    assert(!empty); // checks retirement_sandbox_rule as retirement-sandbox with ledger_retirement_client::check_retirement_sandbox in ledger_retirement_boundary::retirement_checks_path_size_and_sandbox_before_effects
    let allowed = retirement_sandbox(sandbox);
    assert(allowed ==> 1 <= vstd::utf8::encode_utf8(sandbox@).len() <= 256);
}

pub fn check_retirement_sandbox_identity(observed: &str, expected: &str) {
    proof! { reveal_strlit("first"); reveal_strlit("second"); }
    let different = retirement_sandbox_identity("first", "second");
    assert(!different); // checks retirement_sandbox_identity_rule as retirement-sandbox-identity with ledger_retirement_client::check_retirement_sandbox_identity in ledger_retirement_boundary::retirement_rejects_foreign_or_quarantined_rows
    let same = retirement_sandbox_identity(observed, expected);
    assert(same <==> observed@ == expected@);
}

pub fn check_retirement_agent() {
    let quarantined = retirement_agent(true);
    assert(!quarantined); // checks retirement_agent_rule as retirement-agent with ledger_retirement_client::check_retirement_agent in ledger_retirement_boundary::retirement_rejects_foreign_or_quarantined_rows
    let clean = retirement_agent(false);
    assert(clean);
}

pub fn check_retirement_sandbox_query(sandbox: &str) {
    let root = retirement_sandbox_query(sandbox);
    assert(root.max_seconds == 10); // checks retirement_sandbox_query_rule as retirement-sandbox-query with ledger_retirement_client::check_retirement_sandbox_query in ledger_retirement_boundary::retirement_queries_keep_physical_keys_and_one_extra_slot
    assert(root.collection@ == "sandboxes"@ && root.key@ == "_id"@ && root.value@ == sandbox@);
}

pub fn check_retirement_child_query(sandbox: &str, ids: &[String]) {
    let workspaces = retirement_child_query(sandbox, RetirementScope::Workspaces, 16_384);
    assert(workspaces.limit == 16_385); // checks retirement_child_query_rule as retirement-child-query with ledger_retirement_client::check_retirement_child_query in ledger_retirement_boundary::retirement_queries_keep_physical_keys_and_one_extra_slot
    assert(workspaces.collection@ == "workspaces"@ && workspaces.parent is None);
    assert(workspaces.sort_key@ == "_id"@ && workspaces.sort_direction == 1 && workspaces.max_seconds == 10);
    assert(workspaces.sandbox_keys[0]@ == "sandbox_id"@ && workspaces.sandbox_keys[1]@ == "record.sandbox_id"@);
    assert(workspaces.sandbox@ == sandbox@);
    let worktrees = retirement_child_query(sandbox, RetirementScope::Worktrees(ids), 0);
    assert(worktrees.limit == 1 && worktrees.collection@ == "worktrees"@);
    assert(worktrees.parent matches Some(parent) && parent.ids@ == ids@
        && parent.keys[0]@ == "workspace_id"@ && parent.keys[1]@ == "record.workspace_id"@);
    let agents = retirement_child_query(sandbox, RetirementScope::Agents(ids), u32::MAX);
    assert(agents.limit == 4_294_967_296 && agents.collection@ == "agents"@);
    assert(agents.parent matches Some(parent) && parent.ids@ == ids@
        && parent.keys[0]@ == "worktree_id"@ && parent.keys[1]@ == "record.worktree_id"@);
}

pub fn check_retirement_effects() {
    let plan = retirement_effects();
    assert(plan.create_new); // checks retirement_effects_rule as retirement-effects with ledger_retirement_client::check_retirement_effects in ledger_retirement_boundary::retirement_output_is_private_and_summary_cannot_authorize_apply
    assert(plan.output_mode == 0o600 && plan.observation_timeout_secs == 60 && plan.incomplete_length == 0);
    assert(plan.writes[0] is Bytes && plan.writes[1] is FileSync && plan.writes[2] is DirectorySync);
}

pub fn check_retirement_summary(digest: u8, source: u8, agents: u64, worktrees: u64, deleted: usize, removed: usize) {
    let summary = retirement_summary(digest, source, agents, worktrees, deleted, removed);
    assert(!summary.apply_authority); // checks retirement_summary_rule as retirement-summary with ledger_retirement_client::check_retirement_summary in ledger_retirement_boundary::retirement_output_is_private_and_summary_cannot_authorize_apply
    assert(!summary.quiescence_verified);
    assert(summary.format@ == "runtime-ledger-retirement-observation-summary-v1"@);
    assert(summary.digest == digest && summary.source_digest == source);
    assert(summary.agents == agents && summary.worktrees == worktrees);
    assert(summary.deleted_agents == deleted && summary.removed_worktrees == removed);
}

pub fn check_retirement_evidence_start(digest: u8) {
    let empty = retirement_evidence_start(43u8);
    assert(empty.1 == 0); // checks retirement_evidence_start_rule as retirement-evidence-start with ledger_retirement_client::check_retirement_evidence_start in ledger_retirement_boundary::retirement_evidence_starts_with_the_original_digest_and_no_charge
    assert(empty.0 == 43);
    let original = retirement_evidence_start(digest);
    assert(original.0 == digest && original.1 == 0);
}

} // verus!
