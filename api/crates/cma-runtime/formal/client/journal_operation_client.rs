use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::journal_operation::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_worktree_operation(workspace: &str, name: &str) {
    let operation = journal_worktree_operation_id(workspace, name, JournalWorktreeAction::Add);
    assert(operation@ == "worktree:"@ + workspace@ + ":"@ + name@ + ":add:v1"@); // checks journal_worktree_operation_id_rule with journal_operation_client::check_worktree_operation in journal_operation::journal_operation_names_keep_coordinate_and_action
    let removal = journal_worktree_operation_id(workspace, name, JournalWorktreeAction::Remove);
    assert(removal@ == "worktree:"@ + workspace@ + ":"@ + name@ + ":remove:v1"@);
}

pub fn check_home_operation(agent: &str) {
    let operation = journal_home_operation_id(agent, JournalHomeAction::Create);
    assert(operation@ == "agent:"@ + agent@ + ":home:create:v1"@); // checks journal_home_operation_id_rule with journal_operation_client::check_home_operation in journal_operation::journal_operation_names_keep_coordinate_and_action
    let removal = journal_home_operation_id(agent, JournalHomeAction::Remove);
    assert(removal@ == "agent:"@ + agent@ + ":home:remove:v1"@);
}

pub fn check_journal_selector(option_like: &str)
    requires
        option_like.spec_bytes().len() > 0,
        option_like.spec_bytes()[0] == b'-',
{
    proof { reveal_strlit(""); }
    let empty = journal_worktree_selector("");
    assert(!empty); // checks journal_worktree_selector_rule with journal_operation_client::check_journal_selector in journal_operation::journal_selector_refuses_unicode_whitespace_and_option_syntax
    let option = journal_worktree_selector(option_like);
    assert(!option);
}

pub fn check_journal_cwd() {
    let absent = journal_worktree_cwd(None);
    assert(!absent); // checks journal_worktree_cwd_rule with journal_operation_client::check_journal_cwd in journal_operation::journal_working_directory_needs_two_safe_components
    let wrong = [PathPart::Root, PathPart::Normal(b".worktrees"), PathPart::Normal(b"n")];
    let allowed = journal_worktree_cwd(Some(&wrong));
    assert(!allowed);
}

pub fn check_mutation_operation_binding(agent: &str) {
    let subject = OperationEvidence::RemoveAgentHome { agent, digest_valid: true };
    let allowed = journal_operation_subject("", b"req", b"payload", subject);
    assert(!allowed); // checks journal_operation_subject_rule with journal_operation_client::check_mutation_operation_binding in journal_operation::journal_operation_binds_the_original_tagged_subject
    let subject = OperationEvidence::InstallSkill(cma_runtime::skill_install_policy::SkillInstallEvidence {
        operation: "",
        digest: b"",
        computed_digest: b"",
        agent: "",
        current: cma_runtime::skill_install_policy::SkillVersion { id: "", version: None, archive: b"" },
        upgrade: None,
    });
    let allowed = journal_operation_subject("", b"", b"", subject);
    assert(!allowed);
}

}
