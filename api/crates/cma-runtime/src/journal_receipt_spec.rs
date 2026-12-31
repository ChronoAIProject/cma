use crate::enforcement::{lowercase_hex, same_bytes};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn journal_agent_path_bytes_rule(agent: Seq<u8>, path: Option<&[PathPart<'_>]>) -> bool {
    path.is_some() && path.unwrap()@.len() == 4
        && (match (path.unwrap()@[0], path.unwrap()@[1], path.unwrap()@[2], path.unwrap()@[3]) {
            (PathPart::Normal(private), PathPart::Normal(agents), PathPart::Normal(slot), PathPart::Normal(home)) =>
                same_bytes(private@, b".cma"@) && same_bytes(agents@, b"agents"@)
                    && same_bytes(slot@, agent) && same_bytes(home@, b"home"@),
            _ => false,
        })
}

pub open spec fn journal_worktree_path_bytes_rule(
    workspace: Seq<u8>, name: Seq<u8>, path: Option<&[PathPart<'_>]>,
) -> bool {
    path.is_some() && path.unwrap()@.len() == 3
        && (match (path.unwrap()@[0], path.unwrap()@[1], path.unwrap()@[2]) {
            (PathPart::Normal(w), PathPart::Normal(parent), PathPart::Normal(n)) => same_bytes(w@, workspace)
                && same_bytes(parent@, b".worktrees"@) && same_bytes(n@, name),
            _ => false,
        })
}

pub open spec fn journal_agent_path_rule(agent: Seq<u8>, path: Option<&[PathPart<'_>]>, allowed: bool) -> bool {
    allowed == journal_agent_path_bytes_rule(agent, path)
}

pub open spec fn journal_worktree_path_rule(
    workspace: Seq<u8>, name: Seq<u8>, path: Option<&[PathPart<'_>]>, allowed: bool,
) -> bool {
    allowed == journal_worktree_path_bytes_rule(workspace, name, path)
}

pub open spec fn journal_worktree_branch_rule(name: &str, branch: Seq<char>) -> bool {
    branch =~= "cma/"@ + name@
}

pub open spec fn receipt_identity_is(actual: ReceiptIdentity<'_>, expected: ReceiptIdentity<'_>) -> bool {
    same_bytes(actual.0@, expected.0@) && same_bytes(actual.1@, expected.1@)
        && same_bytes(actual.2@, expected.2@)
}

pub open spec fn journal_decoded_receipt_rule(
    operation: &[u8], digest: &[u8], subject: ReceiptSubject<'_>, receipt: DecodedReceipt<'_>,
    allowed: bool,
) -> bool {
    let found = match (subject, receipt) {
        (
            ReceiptSubject::AddWorktree { workspace, name },
            DecodedReceipt::WorktreeAdd { identity, name: actual, branch, path, commit },
        ) => {
            &&& same_bytes(identity.0@, operation@) && same_bytes(identity.1@, digest@)
                && same_bytes(identity.2@, workspace.spec_bytes())
            &&& same_bytes(actual.spec_bytes(), name.spec_bytes())
            &&& same_bytes(branch.spec_bytes(), encode_utf8("cma/"@ + name@))
            &&& journal_worktree_path_bytes_rule(workspace.spec_bytes(), name.spec_bytes(), path)
            &&& (lowercase_hex(commit.spec_bytes(), 40) || lowercase_hex(commit.spec_bytes(), 64))
        },
        (ReceiptSubject::RemoveWorktree { workspace, name }, DecodedReceipt::WorktreeRemove { identity, name: actual }) =>
            same_bytes(identity.0@, operation@) && same_bytes(identity.1@, digest@)
                && same_bytes(identity.2@, workspace.spec_bytes()) && same_bytes(actual.spec_bytes(), name.spec_bytes()),
        (ReceiptSubject::InstallSkill { request, skill, archive }, DecodedReceipt::Skill { identity, skill: actual, archive: saved }) =>
            same_bytes(request.0@, operation@) && same_bytes(request.1@, digest@)
                && receipt_identity_is(identity, request) && same_bytes(actual.spec_bytes(), skill.spec_bytes())
                && same_bytes(saved.spec_bytes(), archive.spec_bytes()),
        (ReceiptSubject::CreateAgentHome { agent }, DecodedReceipt::AgentHome { identity, path }) =>
            same_bytes(identity.0@, operation@) && same_bytes(identity.1@, digest@)
                && same_bytes(identity.2@, agent.spec_bytes()) && journal_agent_path_bytes_rule(agent.spec_bytes(), path),
        (
            ReceiptSubject::OpenAgent { agent, cwd, home },
            DecodedReceipt::AgentOpen { identity, cwd: actual_cwd, home: actual_home, conversation },
        ) => same_bytes(identity.0@, operation@) && same_bytes(identity.1@, digest@)
            && same_bytes(identity.2@, agent.spec_bytes()) && conversation.is_none()
            && same_bytes(actual_cwd.spec_bytes(), cwd.spec_bytes()) && same_bytes(actual_home.spec_bytes(), home.spec_bytes()),
        (
            ReceiptSubject::CloseAgent { agent } | ReceiptSubject::RemoveAgentHome { agent },
            DecodedReceipt::AgentRemoval { identity },
        ) => same_bytes(identity.0@, operation@) && same_bytes(identity.1@, digest@)
            && same_bytes(identity.2@, agent.spec_bytes()),
        _ => false,
    };
    allowed <==> found
}

}
