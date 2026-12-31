use cma_sandbox_domain::sandbox_origin::{SandboxOrigin, valid_origin_text};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_origin_equality(current: &SandboxOrigin, proposed: &SandboxOrigin) {
    let manual = SandboxOrigin::Manual;
    let trigger = SandboxOrigin::Trigger { launch_id: "one".to_owned() };
    let lifecycle = SandboxOrigin::Lifecycle { operation_id: "one".to_owned() };
    let same = manual.matches_retained(&manual);
    let different = trigger.matches_retained(&lifecycle);
    assert(same && !different); // checks sandbox_origin_equality_rule with sandbox_origin_client::check_sandbox_origin_equality in sandbox_origin::origin_replay_keys_keep_the_source_namespace
    let result = current.matches_retained(proposed);
    assert(result ==> (current is Manual <==> proposed is Manual));
    assert(result ==> (current is Trigger <==> proposed is Trigger));
    if let (SandboxOrigin::Trigger { launch_id: a }, SandboxOrigin::Trigger { launch_id: b }) = (current, proposed) {
        assert(result <==> a@ == b@);
    }
    if let (SandboxOrigin::Lifecycle { operation_id: a }, SandboxOrigin::Lifecycle { operation_id: b }) = (current, proposed) {
        assert(result <==> a@ == b@);
    }
}

pub fn check_sandbox_origin_replay(origin: &SandboxOrigin) {
    let manual = SandboxOrigin::Manual;
    let absent = manual.replay_key();
    assert(absent is None);
    let key = origin.replay_key();
    assert((origin is Manual) == (key is None));
    if let SandboxOrigin::Trigger { launch_id } = origin {
        assert(key->Some_0.0@ == "trigger"@ && key->Some_0.1@ == launch_id@); // checks sandbox_origin_replay_rule with sandbox_origin_client::check_sandbox_origin_replay in sandbox_origin::origin_replay_keys_keep_the_source_namespace
    }
    if let SandboxOrigin::Lifecycle { operation_id } = origin {
        assert(key->Some_0.0@ == "lifecycle"@ && key->Some_0.1@ == operation_id@);
    }
}

pub fn check_origin_text() {
    let empty = valid_origin_text("");
    let blank = valid_origin_text(" ");
    let text = valid_origin_text("x");
    proof {
        reveal_strlit("");
        reveal_strlit(" ");
        reveal_strlit("x");
        assert(" "@ =~= seq![' ']);
        assert("x"@ =~= seq!['x']);
        assert(vstd::utf8::encode_utf8(seq!['x']).len() == 1) by (compute);
    }
    assert(!empty); // checks valid_origin_text_rule with sandbox_origin_client::check_origin_text in sandbox_origin::origin_validation_refuses_controls_and_overlong_text
    assert(!blank);
    assert(text);
}

pub fn check_sandbox_origin_valid() {
    let manual = SandboxOrigin::Manual;
    let valid = manual.is_valid();
    assert(valid); // checks sandbox_origin_valid_rule with sandbox_origin_client::check_sandbox_origin_valid in sandbox_origin::origin_validation_refuses_controls_and_overlong_text
}

} // verus!
