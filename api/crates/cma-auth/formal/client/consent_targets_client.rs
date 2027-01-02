use cma_auth::consent_targets::*;
use vstd::prelude::*;

verus! {

pub fn check_target_action() {
    let target = Selection::Create { sandbox: true, workspace: true };
    let ambiguous = target_action(TargetPoint::Select { review: false, target });
    let hidden = target_action(TargetPoint::Profile {
        requested: 1,
        row: Some(ProfileFacts { exact: true, retired: false, owned: false, public: false }),
    });
    let missing = target_action(TargetPoint::Resolved { review: true, target: Selection::Profile, found: false });
    assert(ambiguous is Skip && hidden is Skip);
    assert(missing is Skip); // checks target_action_rule with consent_targets_client::check_target_action in consent_targets::only_resolved_new_keys_reach_review
}

pub fn check_inline_scope() {
    let names = ["other", "api-github", "api-github"];
    let ids: &[&str] = &names;
    let pin = inline_scope(InlineStep::Credentials { services: ids, pin: true, connection: true });
    let duplicate = inline_scope(InlineStep::Validated {
        services: ids, repository: true, public: false, message: true, operation: false,
    });
    proof {
        reveal_strlit("other");
        reveal_strlit("api-github");
    }
    assert(!github_absent(ids)) by {
        assert(ids@[1]@ == "api-github"@);
    }
    assert(ids@[0]@ != "api-github"@);
    assert(duplicate is Keep);
    assert(ids@[1]@ == "api-github"@);
    assert(pin == ScopeChange::Pin { index: 1 }); // checks inline_scope_rule with consent_targets_client::check_inline_scope in consent_targets::only_the_first_exact_github_service_is_pinned
}

}
