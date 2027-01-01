use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn creation_metadata_lookup_rule(agent: &str, result: (&str, i64)) -> bool {
    result.0@ == agent@ && result.1 == 1
}

pub open spec fn creation_metadata_identity_rule(
    expected: CreationIdentity<'_>, agent: &str, sequence: u64, created: Option<(&str, &str)>, result: bool,
) -> bool {
    result == (agent@ == expected.agent@ && sequence == 1
        && (created matches Some((workspace, worktree))
            && (workspace@, worktree@) == (expected.workspace@, expected.worktree@)))
}

}
