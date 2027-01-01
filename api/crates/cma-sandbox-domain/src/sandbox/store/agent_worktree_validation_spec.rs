use crate::workspace_commit::workspace_hex_byte;

verus! {

pub open spec fn worktree_publication_delta_rule(
    current: &Worktree, offered: Option<&VersionedWorktree>, kind: PublicationKind,
    result: Result<(), SandboxStoreError>,
) -> bool {
    let binding = kind is WorkspaceBound;
    let failing_creation = kind is StartupFailure && current.status is Creating;
    let admitted = match offered {
        None => !binding && !failing_creation,
        Some(delta) => {
            let next = &delta.worktree;
            let commit = vstd::utf8::encode_utf8(next.base_commit@);
            let allowed_status_and_commit = if binding {
                current.status is Creating && next.status is Creating
                    && current.base_commit@.len() == 0
                    && (commit.len() == 40 || commit.len() == 64)
                    && forall |i: int| 0 <= i < commit.len() ==> workspace_hex_byte(#[trigger] commit[i])
            } else {
                failing_creation && next.status is Failed && next.base_commit@ == current.base_commit@
            };
            let successor = if current.revision == u64::MAX { 0 } else { current.revision as int + 1 };
            let retained_identities =
                (next.id.0@, next.workspace_id.0@, next.sandbox_id.0@, next.owner.0@)
                    == (current.id.0@, current.workspace_id.0@, current.sandbox_id.0@, current.owner.0@);
            let retained_agent = match (&current.agent_id, &next.agent_id) {
                (Some(previous), Some(proposed)) => previous.0@ == proposed.0@,
                (None, None) => true,
                _ => false,
            };
            allowed_status_and_commit && delta.expected_revision == current.revision
                && next.revision as int == successor
                && retained_identities && retained_agent
                && (next.name@, next.path@, next.branch@) == (current.name@, current.path@, current.branch@)
        },
    };
    result == if admitted { Ok(()) } else { Err(SandboxStoreError::Conflict) }
}

}
