use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::journal_receipt::*;
use vstd::prelude::*;

verus! {

pub fn check_agent_receipt_path(agent: &[u8]) {
    let parts = [PathPart::Normal(b".cma"), PathPart::Normal(b"agents"), PathPart::Normal(agent), PathPart::Normal(b"home")];
    let path = journal_agent_path(agent, Some(&parts));
    assert(path); // checks journal_agent_path_rule with journal_receipt_client::check_agent_receipt_path in journal_receipt::journal_receipt_paths_use_original_custody
    let bad = journal_agent_path(agent, None);
    assert(!bad);
}

pub fn check_worktree_receipt_path(workspace: &[u8], name: &[u8]) {
    let parts = [PathPart::Normal(workspace), PathPart::Normal(b".worktrees"), PathPart::Normal(name)];
    let path = journal_worktree_path(workspace, name, Some(&parts));
    assert(path);
    let bad = journal_worktree_path(workspace, name, None);
    assert(!bad); // checks journal_worktree_path_rule with journal_receipt_client::check_worktree_receipt_path in journal_receipt::journal_receipt_paths_use_original_custody
}

pub fn check_branch_name(name: &str) {
    let branch = journal_worktree_branch(name);
    assert(branch@ == "cma/"@ + name@); // checks journal_worktree_branch_rule with journal_receipt_client::check_branch_name in journal_receipt::journal_receipt_branch_is_derived_from_name
}

pub fn check_open_receipt(agent: &str, cwd: &str, home: &str) {
    let subject = ReceiptSubject::OpenAgent { agent, cwd, home };
    let identity: (&[u8], &[u8], &[u8]) = (b"id", b"req", agent.as_bytes());
    let from_other = DecodedReceipt::AgentOpen { identity, cwd, home, conversation: Some(b"foreign") };
    let rejected = journal_decoded_receipt(b"id", b"req", subject, from_other);
    assert(!rejected); // checks journal_decoded_receipt_rule with journal_receipt_client::check_open_receipt in journal_receipt::journal_decoded_receipt_matches_every_original_field
    let subject = ReceiptSubject::OpenAgent { agent, cwd, home };
    let original = DecodedReceipt::AgentOpen { identity, cwd, home, conversation: None };
    let accepted = journal_decoded_receipt(b"id", b"req", subject, original);
    assert(accepted);
}

}
