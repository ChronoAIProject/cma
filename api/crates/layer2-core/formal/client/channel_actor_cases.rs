use cma_types::{resource_access::ResourceActor, LaunchId, SubjectId};
use layer2_core::sandbox::channel_usage::{channel_actor_text, same_channel_actor, valid_actor};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_channel_actor_text(value: &str) {
    let actual = channel_actor_text(value);
    let ordinary = channel_actor_text(" A ");
    let blank = channel_actor_text(" ");
    let empty = channel_actor_text("");
    let control = channel_actor_text("A\u{0085}");
    proof {
        reveal_strlit(" A ");
        reveal_strlit(" ");
        reveal_strlit("");
        reveal_strlit("A\u{0085}");
        assert(vstd::string::is_ascii(" A "));
        vstd::string::is_ascii_spec_bytes(" A ");
        assert(" A "@[1] == 'A');
        assert(!" A "@[1].is_whitespace());
        assert(exists |i: int| #![trigger " A "@[i]] 0 <= i < " A "@.len() && !" A "@[i].is_whitespace()) by {
            assert(0 <= 1 < " A "@.len() && !" A "@[1].is_whitespace());
        };
        assert(' '.is_whitespace());
        assert("A\u{0085}"@[1] as u32 == 133);
    }
    assert((actual ==> value.spec_bytes().len() <= 256)
        && ordinary && !blank && !empty && !control); // checks channel_actor_text_rule with check_channel_actor_text in sandbox::store::memory::agent_admission_tests::channel_usage::channel_mutation_checks_original_actor_and_sandbox_fence
}

pub fn check_retained_channel_actor() {
    let human = ResourceActor::Human { subject: SubjectId("A".to_owned()) };
    let blank_api = ResourceActor::Api {
        subject: SubjectId("A".to_owned()),
        delegation_id: Some("".to_owned()),
    };
    let trigger = ResourceActor::Trigger {
        subject: SubjectId("A".to_owned()),
        launch_id: LaunchId("launch".to_owned()),
    };
    let accepted = valid_actor(&human);
    let invalid = valid_actor(&blank_api);
    let refused = valid_actor(&trigger);
    proof {
        reveal_strlit("A");
        reveal_strlit("");
        assert(vstd::string::is_ascii("A"));
        vstd::string::is_ascii_spec_bytes("A");
        assert(!'A'.is_whitespace());
    }
    assert(accepted && !invalid && !refused); // checks retained_channel_actor_rule with check_retained_channel_actor in sandbox::store::memory::agent_admission_tests::channel_usage::channel_mutation_checks_original_actor_and_sandbox_fence
}

pub fn check_exact_replay_actor(subject: SubjectId, delegation: Option<String>) {
    let human = ResourceActor::Human { subject: SubjectId("owner".to_owned()) };
    let ghost expected_subject = subject.0@;
    let ghost expected_delegation = delegation;
    let api = ResourceActor::Api { subject, delegation_id: delegation };
    let original = ResourceActor::Api {
        subject: SubjectId("owner".to_owned()),
        delegation_id: Some("original".to_owned()),
    };
    let changed = ResourceActor::Api {
        subject: SubjectId("owner".to_owned()),
        delegation_id: Some("other".to_owned()),
    };
    let same = same_channel_actor(&original, &original);
    let different_kind = same_channel_actor(&original, &human);
    let different_delegation = same_channel_actor(&original, &changed);
    let actual = same_channel_actor(&original, &api);
    proof {
        reveal_strlit("owner");
        reveal_strlit("original");
        reveal_strlit("other");
    }
    assert(actual == (expected_subject == "owner"@
        && (expected_delegation matches Some(id) && id@ == "original"@))
        && same && !different_kind && !different_delegation); // checks exact_replay_actor_rule with check_exact_replay_actor in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_concurrent_retry_and_later_replay_keep_exact_original_event
}

}
