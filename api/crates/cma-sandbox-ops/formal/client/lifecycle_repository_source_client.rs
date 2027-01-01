use cma_sandbox_ops::lifecycle_repository_source_rules::{
    lifecycle_checkout_ref, lifecycle_repository_source, lifecycle_task_repository_segment,
    RepositorySource,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_lifecycle_task_repository_segment_rule() {
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![97u8]);
        reveal_strlit(".git");
        assert(".git"@ =~= seq!['.', 'g', 'i', 't']);
        is_ascii_spec_bytes(".git");
        assert(".git".spec_bytes() =~= seq![46u8, 103u8, 105u8, 116u8]);
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        is_ascii_spec_bytes("");
        assert("".spec_bytes() =~= Seq::<u8>::empty());
        reveal_strlit("a/b");
        assert("a/b"@ =~= seq!['a', '/', 'b']);
        is_ascii_spec_bytes("a/b");
        assert("a/b".spec_bytes() =~= seq![97u8, 47u8, 98u8]);
    }
    let ordinary = lifecycle_task_repository_segment("a");
    let metadata = lifecycle_task_repository_segment(".git");
    let empty = lifecycle_task_repository_segment("");
    let nested = lifecycle_task_repository_segment("a/b");
    assert(ordinary && !metadata && !empty && !nested); // checks lifecycle_task_repository_segment_rule with lifecycle_repository_source_client::check_lifecycle_task_repository_segment_rule in lifecycle_validation::task_repository_segment_refuses_dot_metadata_and_non_grammar
}

pub fn check_lifecycle_repository_source_rule() {
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![97u8]);
        reveal_strlit("b");
        assert("b"@ =~= seq!['b']);
        is_ascii_spec_bytes("b");
        assert("b".spec_bytes() =~= seq![98u8]);
        reveal_strlit(".git");
        assert(".git"@ =~= seq!['.', 'g', 'i', 't']);
        is_ascii_spec_bytes(".git");
        assert(".git".spec_bytes() =~= seq![46u8, 103u8, 105u8, 116u8]);
        reveal_strlit("https");
        reveal_strlit("github.com");
        reveal_strlit("");
        reveal_strlit("other");
    }
    let clean = ["a", "b"];
    let later_bad = ["a", ".git"];
    let base = RepositorySource {
        scheme: "https", host: Some("github.com"), username: "", password: false,
        port: false, query: false, fragment: false, segments: &clean,
    };
    let current = lifecycle_repository_source(base, true);
    let second = lifecycle_repository_source(RepositorySource { segments: &later_bad, ..base }, true);
    let ordinary = lifecycle_repository_source(RepositorySource { segments: &later_bad, ..base }, false);
    let port = lifecycle_repository_source(RepositorySource { port: true, ..base }, false);
    let foreign = lifecycle_repository_source(RepositorySource { host: Some("other"), ..base }, false);
    assert(current && !second && ordinary && !port && !foreign); // checks lifecycle_repository_source_rule with lifecycle_repository_source_client::check_lifecycle_repository_source_rule in lifecycle_validation::repository_source_uses_both_actual_segments
}

pub fn check_lifecycle_checkout_ref_rule() {
    proof {
        reveal_strlit("a/b");
        assert("a/b"@ =~= seq!['a', '/', 'b']);
        is_ascii_spec_bytes("a/b");
        assert("a/b".spec_bytes() =~= seq![97u8, 47u8, 98u8]);
        reveal_strlit("-a");
        assert("-a"@ =~= seq!['-', 'a']);
        is_ascii_spec_bytes("-a");
        assert("-a".spec_bytes() =~= seq![45u8, 97u8]);
        reveal_strlit("a..b");
        assert("a..b"@ =~= seq!['a', '.', '.', 'b']);
        is_ascii_spec_bytes("a..b");
        assert("a..b".spec_bytes() =~= seq![97u8, 46u8, 46u8, 98u8]);
        reveal_strlit("a@{b");
        assert("a@{b"@ =~= seq!['a', '@', '{', 'b']);
        is_ascii_spec_bytes("a@{b");
        assert("a@{b".spec_bytes() =~= seq![97u8, 64u8, 123u8, 98u8]);
        reveal_strlit("-a..@{ b");
        assert("-a..@{ b"@ =~= seq!['-', 'a', '.', '.', '@', '{', ' ', 'b']);
        is_ascii_spec_bytes("-a..@{ b");
        assert("-a..@{ b".spec_bytes() =~= seq![45u8, 97u8, 46u8, 46u8, 64u8, 123u8, 32u8, 98u8]);
        reveal_strlit("a\0b");
        assert("a\0b"@ =~= seq!['a', '\0', 'b']);
        is_ascii_spec_bytes("a\0b");
        assert("a\0b".spec_bytes() =~= seq![97u8, 0u8, 98u8]);
    }
    let current = lifecycle_checkout_ref("a/b", true);
    let leading = lifecycle_checkout_ref("-a", true);
    let consecutive = lifecycle_checkout_ref("a..b", true);
    let selector = lifecycle_checkout_ref("a@{b", true);
    let legacy = lifecycle_checkout_ref("-a..@{ b", false);
    let control = lifecycle_checkout_ref("a\0b", false);
    assert(current && !leading && !consecutive && !selector && legacy && !control); // checks lifecycle_checkout_ref_rule with lifecycle_repository_source_client::check_lifecycle_checkout_ref_rule in lifecycle_validation::checkout_ref_keeps_legacy_text_and_excludes_task_syntax
}

}
