use crate::decisions::{component_alphabet, safe_component_name};
use crate::enforcement::{git_selector_rule, same_bytes};
use crate::journal_receipt::journal_agent_path_bytes_rule;
use crate::skill_install_policy::skill_install_refusal_rule;
use cma_runtime_wire::agent_process_identity::process_incarnation_rule;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn worktree_operation_name(workspace: &str, name: &str, action: JournalWorktreeAction) -> Seq<char> {
    "worktree:"@ + workspace@ + ":"@ + name@ + (if action is Add { ":add:v1"@ } else { ":remove:v1"@ })
}

pub open spec fn journal_worktree_operation_id_rule(workspace: &str, name: &str, action: JournalWorktreeAction, text: Seq<char>) -> bool {
    text =~= worktree_operation_name(workspace, name, action)
}

pub open spec fn agent_home_operation_name(agent: &str, action: JournalHomeAction) -> Seq<char> {
    "agent:"@ + agent@ + (if action is Create { ":home:create:v1"@ } else { ":home:remove:v1"@ })
}

pub open spec fn journal_home_operation_id_rule(agent: &str, action: JournalHomeAction, text: Seq<char>) -> bool {
    text =~= agent_home_operation_name(agent, action)
}

pub open spec fn selector_contains_whitespace(selector: Seq<char>, count: int) -> bool {
    exists|i: int| 0 <= i < count && (#[trigger] selector[i]).is_whitespace()
}

pub open spec fn selector_whitespace_scan(selector: Seq<char>, remaining: Seq<char>, whitespace: bool) -> bool {
    let consumed = selector.len() - remaining.len();
    &&& 0 <= consumed <= selector.len()
    &&& remaining =~= selector.skip(consumed)
    &&& whitespace == selector_contains_whitespace(selector, consumed)
}

pub open spec fn journal_worktree_selector_rule(selector: &str, allowed: bool) -> bool {
    git_selector_rule(selector.spec_bytes(), selector_contains_whitespace(selector@, selector@.len() as int), allowed)
}

pub open spec fn journal_worktree_cwd_rule(path: Option<&[PathPart<'_>]>, allowed: bool) -> bool {
    allowed <==> path.is_some() && path.unwrap()@.len() == 3
        && match (path.unwrap()@[0], path.unwrap()@[1], path.unwrap()@[2]) {
            (PathPart::Normal(workspace), PathPart::Normal(parent), PathPart::Normal(name)) =>
                same_bytes(parent@, b".worktrees"@)
                    && safe_component_name(workspace, true) && safe_component_name(name, true),
            _ => false,
        }
}

pub open spec fn journal_name_component(bytes: Seq<u8>) -> bool {
    1 <= bytes.len() <= 64 && bytes[0] != b'.'
        && (forall|i: int| 0 <= i < bytes.len() ==> component_alphabet(#[trigger] bytes[i]))
}

pub open spec fn journal_operation_subject_rule(
    operation: &str, digest: &[u8], payload: &[u8], evidence: OperationEvidence<'_>, allowed: bool,
) -> bool {
    let operation_bytes = operation.spec_bytes();
    let same_digest = same_bytes(digest@, payload@);
    let valid = match evidence {
        OperationEvidence::AddWorktree { workspace, name, base, digest_valid } => {
            &&& digest_valid && operation_bytes.len() <= 256 && same_digest
            &&& journal_name_component(workspace.spec_bytes()) && journal_name_component(name.spec_bytes())
            &&& journal_worktree_selector_rule(base, true)
            &&& same_bytes(operation_bytes, encode_utf8(worktree_operation_name(workspace, name, JournalWorktreeAction::Add)))
        },
        OperationEvidence::RemoveWorktree { workspace, name, digest_valid } => {
            &&& digest_valid && operation_bytes.len() <= 256 && same_digest
            &&& journal_name_component(workspace.spec_bytes()) && journal_name_component(name.spec_bytes())
            &&& same_bytes(operation_bytes, encode_utf8(worktree_operation_name(workspace, name, JournalWorktreeAction::Remove)))
        },
        OperationEvidence::InstallSkill(skill) =>
            skill_install_refusal_rule(skill, None) && same_digest
                && same_bytes(operation_bytes, skill.operation.spec_bytes())
                && same_bytes(digest@, skill.digest@),
        OperationEvidence::CreateAgentHome { agent } => journal_name_component(agent.spec_bytes())
            && same_bytes(operation_bytes, encode_utf8(agent_home_operation_name(agent, JournalHomeAction::Create))),
        OperationEvidence::OpenAgent { agent, cwd, home } =>
            journal_name_component(agent.spec_bytes()) && process_incarnation_rule(AgentProcessAction::Open, agent, operation).is_some()
                && journal_agent_path_bytes_rule(agent.spec_bytes(), home) && journal_worktree_cwd_rule(cwd, true),
        OperationEvidence::CloseAgent { agent, digest_valid } =>
            journal_name_component(agent.spec_bytes()) && process_incarnation_rule(AgentProcessAction::Close, agent, operation).is_some() && digest_valid && same_digest,
        OperationEvidence::RemoveAgentHome { agent, digest_valid } =>
            journal_name_component(agent.spec_bytes()) && digest_valid && same_digest
                && same_bytes(operation_bytes, encode_utf8(agent_home_operation_name(agent, JournalHomeAction::Remove))),
    };
    allowed <==> valid
}

}
