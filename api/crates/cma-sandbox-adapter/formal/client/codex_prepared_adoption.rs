use cma_sandbox_adapter::{
    codex_prepared_adoption_policy::{
        prepared_branch_allowed, prepared_commit_allowed, prepared_component, prepared_readback_allowed,
        prepared_receipt_allowed, prepared_request_allowed, PreparedAdoptionIdentity,
    },
    codex_prepared_paths::{codex_open_binding, prepared_worktree_path},
};
use cma_runtime_wire::provider_finality::provider_finality_identifier_rule;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{is_ascii_chars, is_ascii_chars_encode_utf8};

verus! {

pub fn check_prepared_worktree(root: &str, workspace: &str, worktree: &str) {
    let path = prepared_worktree_path(root, workspace, worktree);
    let ghost prefix = root@ + "/"@ + workspace@;
    let ghost suffix = "/.worktrees/"@ + worktree@;
    assert(path@.take(prefix.len() as int) =~= prefix && path@.skip(prefix.len() as int) =~= suffix); // checks codex_prepared_worktree_rule with check_prepared_worktree in codex_prepared_adoption_boundaries
    let fixed = prepared_worktree_path("/home/cma", "repo", "wt-7");
    assert(fixed@ =~= "/home/cma"@ + "/"@ + "repo"@ + "/.worktrees/"@ + "wt-7"@);
}

pub fn check_adoption_component(value: &str, slash: usize)
    requires slash < value.spec_bytes().len(), value.spec_bytes()[slash as int] == b'/',
{
    let traverses = prepared_component(value);
    let nested = prepared_component("foo/bar");
    let current = prepared_component(".");
    let normal = prepared_component("a");
    proof {
        reveal_strlit("foo/bar");
        reveal_strlit(".");
        reveal_strlit("..");
        reveal_strlit("a");
        assert("foo/bar"@ =~= seq!['f', 'o', 'o', '/', 'b', 'a', 'r']);
        assert(is_ascii_chars("foo/bar"@));
        is_ascii_chars_encode_utf8("foo/bar"@);
        assert("foo/bar".spec_bytes() =~= seq![102u8, 111u8, 111u8, 47u8, 98u8, 97u8, 114u8]);
        assert("a"@ =~= seq!['a']);
        assert(is_ascii_chars("a"@));
        is_ascii_chars_encode_utf8("a"@);
        assert("a".spec_bytes() =~= seq![97u8]);
        assert(!'a'.is_whitespace()) by (compute);
    }
    assert(!traverses && !nested && !current && normal); // checks codex_prepared_component_rule with check_adoption_component in codex_prepared_adoption_boundaries
}

pub fn check_adoption_request(fence: u64, operation: &str, agent: &str, workspace: &str, worktree: &str) {
    let allowed = prepared_request_allowed(fence, operation, agent, workspace, worktree);
    let ghost invalid_component = |name: &str|
        !provider_finality_identifier_rule(name@) || name@ == "."@ || name@ == ".."@
        || exists |i: int| 0 <= i < name.spec_bytes().len() && #[trigger] name.spec_bytes()[i] == b'/';
    let ghost operation_bytes = operation.spec_bytes();
    let ghost invalid_operation = operation_bytes.len() != 64
        || exists |i: int| 0 <= i < operation_bytes.len()
            && !(48 <= #[trigger] operation_bytes[i] <= 57 || 97 <= operation_bytes[i] <= 102);
    let ghost refused_by_inputs = fence == 0 || invalid_operation || invalid_component(agent)
        || invalid_component(workspace) || invalid_component(worktree);
    assert(!allowed == refused_by_inputs); // checks codex_prepared_request_rule with check_adoption_request in codex_prepared_adoption_boundaries
    let refused = prepared_request_allowed(0, operation, "agent", "repo", "worktree");
    assert(!refused);
}

pub fn check_adoption_readback(
    expected: PreparedAdoptionIdentity<'_>, observed: PreparedAdoptionIdentity<'_>, stream: u128,
) {
    let ghost changed = expected.fence != observed.fence
        || expected.operation@ != observed.operation@
        || expected.conversation@ != observed.conversation@
        || expected.agent@ != observed.agent@
        || expected.home@ != observed.home@
        || expected.worktree@ != observed.worktree@ || stream == 0;
    let allowed = prepared_readback_allowed(expected, observed, stream);
    assert(!allowed == changed); // checks codex_prepared_readback_rule with check_adoption_readback in codex_prepared_adoption_boundaries
}

pub fn check_prepared_branch(name: &str, branch: &str) {

    let allowed = prepared_branch_allowed(name, branch);
    let ghost bytes = branch.spec_bytes();
    let ghost name_bytes = name.spec_bytes();
    let ghost grammar = bytes.len() == name_bytes.len() + 69
        && bytes.take(4) =~= seq![99u8, 109u8, 97u8, 47u8]
        && bytes.subrange(4, 4 + name_bytes.len() as int) =~= name_bytes
        && bytes[4 + name_bytes.len() as int] == 45
        && forall |i: int| 5 + name_bytes.len() <= i < bytes.len()
            ==> 48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102;
    assert(allowed == grammar) by { // checks codex_prepared_branch_rule with check_prepared_branch in codex_prepared_adoption_boundaries
        if allowed {
            assert(bytes.take(4) =~= seq![99u8, 109u8, 97u8, 47u8]) by {
                assert forall |i: int| 0 <= i < 4 implies bytes.take(4)[i] == seq![99u8, 109u8, 97u8, 47u8][i] by {
                    assert(i == 0 || i == 1 || i == 2 || i == 3);
                };
            };
            assert(bytes.subrange(4, 4 + name_bytes.len() as int) =~= name_bytes) by {
                assert forall |i: int| 0 <= i < name_bytes.len()
                    implies bytes.subrange(4, 4 + name_bytes.len() as int)[i] == name_bytes[i] by {
                        assert(bytes.subrange(4, 4 + name_bytes.len() as int)[i] == bytes[4 + i]);
                    };
            };
        }
        if grammar {
            assert forall |i: int| 0 <= i < name_bytes.len()
                implies #[trigger] bytes[4 + i] == name_bytes[i] by {
                    assert(bytes.subrange(4, 4 + name_bytes.len() as int)[i] == bytes[4 + i]);
                };
            assert(bytes[0] == 99 && bytes[1] == 109 && bytes[2] == 97 && bytes[3] == 47);
        }
    };
    let short = prepared_branch_allowed("a", "cma/a-a");
    proof {
        reveal_strlit("a");
        reveal_strlit("cma/a-a");
        assert("a"@ =~= seq!['a']);
        assert(is_ascii_chars("a"@));
        is_ascii_chars_encode_utf8("a"@);
        assert("a".spec_bytes() =~= seq![97u8]);
        assert("cma/a-a"@ =~= seq!['c', 'm', 'a', '/', 'a', '-', 'a']);
        assert(is_ascii_chars("cma/a-a"@));
        is_ascii_chars_encode_utf8("cma/a-a"@);
        assert("cma/a-a".spec_bytes() =~= seq![99u8, 109u8, 97u8, 47u8, 97u8, 45u8, 97u8]);
    }
    assert(!short);
}

pub fn check_prepared_commit(value: &str) {

    let allowed = prepared_commit_allowed(value);
    let ghost bytes = value.spec_bytes();
    let ghost malformed = exists |i: int| 0 <= i < bytes.len()
        && !(48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102);
    assert(!allowed == ((bytes.len() != 40 && bytes.len() != 64) || malformed)); // checks codex_prepared_commit_rule with check_prepared_commit in codex_prepared_adoption_boundaries
    let rejected = prepared_commit_allowed("a");
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        assert(is_ascii_chars("a"@));
        is_ascii_chars_encode_utf8("a"@);
        assert("a".spec_bytes() =~= seq![97u8]);
    }
    assert(!rejected);
}

pub fn check_prepared_receipt(
    expected: PreparedAdoptionIdentity<'_>,
    observed: PreparedAdoptionIdentity<'_>,
    stream: u128,
    name: &str,
    branch: &str,
    commit: &str,
) {
    let ghost identity_changed = observed.fence != expected.fence
        || observed.operation@ != expected.operation@
        || observed.conversation@ != expected.conversation@
        || observed.agent@ != expected.agent@
        || observed.home@ != expected.home@
        || observed.worktree@ != expected.worktree@;
    let ghost commit_bytes = commit.spec_bytes();
    let ghost branch_bytes = branch.spec_bytes();
    let ghost stem_bytes = name.spec_bytes();
    let ghost malformed_branch = branch_bytes.len() != stem_bytes.len() + 69
        || branch_bytes[0] != 99 || branch_bytes[1] != 109
        || branch_bytes[2] != 97 || branch_bytes[3] != 47
        || branch_bytes[stem_bytes.len() as int + 4] != 45
        || (exists |i: int| 0 <= i < stem_bytes.len()
            && #[trigger] branch_bytes[4 + i] != stem_bytes[i])
        || (exists |i: int| stem_bytes.len() + 5 <= i < branch_bytes.len()
            && !(48 <= #[trigger] branch_bytes[i] <= 57 || 97 <= branch_bytes[i] <= 102));
    let ghost malformed_commit = (commit_bytes.len() != 40 && commit_bytes.len() != 64)
        || (exists |i: int| 0 <= i < commit_bytes.len()
            && !(48 <= #[trigger] commit_bytes[i] <= 57 || 97 <= commit_bytes[i] <= 102));
    let allowed = prepared_receipt_allowed(expected, observed, stream, name, branch, commit);
    assert(!allowed == (identity_changed || stream == 0 || malformed_branch || malformed_commit)); // checks codex_prepared_receipt_rule with check_prepared_receipt in codex_prepared_adoption_boundaries
}


pub fn check_codex_open_binding(stored: &str, computed: &str, cwd: &str, worktree: &str) {
    let accepted = codex_open_binding(stored, computed, cwd, worktree);
    let ghost mismatch = stored@ != computed@ || cwd@ != worktree@;
    assert(!accepted == mismatch); // checks codex_open_binding_rule with check_codex_open_binding in codex_open_plan_binding_boundaries

    let same = codex_open_binding("digest", "digest", "/qualified", "/qualified");
    let bad_digest = codex_open_binding("digest", "", "/qualified", "/qualified");
    let bad_path = codex_open_binding("digest", "digest", "", "/qualified");
    proof {
        reveal_strlit("digest");
        reveal_strlit("/qualified");
        reveal_strlit("");
        assert("digest"@.len() > 0 && "/qualified"@.len() > 0 && ""@.len() == 0);
    }
    assert(same && !bad_digest && !bad_path);
}

}
