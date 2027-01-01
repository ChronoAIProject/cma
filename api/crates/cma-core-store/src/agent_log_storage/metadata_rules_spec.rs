use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn legacy_head_digest_input(raw: &[u8], input: (&str, &[u8])) -> bool {
    input.0@ == "cma.agent-log.head.v1\0"@ && input.1@ == raw@
}

pub open spec fn legacy_history_digest_input(
    agent: &str, creation_key: &str, creation_fingerprint: &str, created_at: &str,
    workspace: &str, creation_worktree: &str, input: (&str, [&str; 6]),
) -> bool {
    input.0@ == "cma.agent-log.history.v1\0"@
        && input.1@[0]@ == agent@ && input.1@[1]@ == creation_key@
        && input.1@[2]@ == creation_fingerprint@ && input.1@[3]@ == created_at@
        && input.1@[4]@ == workspace@ && input.1@[5]@ == creation_worktree@
}

}
