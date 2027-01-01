use cma_sandbox_ops::lifecycle_validation_rules::{
    lifecycle_initial_title, lifecycle_retained_context, LifecycleTitleMode,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_initial_title_rule(name: &str) {
    let absent = lifecycle_initial_title(None, name);
    let named = lifecycle_initial_title(Some(LifecycleTitleMode::Named), name);
    let automatic = lifecycle_initial_title(Some(LifecycleTitleMode::Automatic), name);
    assert(absent.is_some() && absent.unwrap()@ == name@ && named.is_some() && named.unwrap()@ == name@ && automatic.is_none()); // checks lifecycle_initial_title_rule with lifecycle_title_context_client::check_lifecycle_initial_title_rule in lifecycle_validation::initial_title_retains_the_exact_name_except_in_automatic_mode
}

pub fn check_lifecycle_retained_context_rule() {
    let valid = [b'a', b'-', b'9'];
    let invalid = [b'.'];
    let workspace_without_image = lifecycle_retained_context(Some(&valid), None, false);
    let workspace_with_image = lifecycle_retained_context(Some(&valid), None, true);
    let sandbox_with_image = lifecycle_retained_context(None, Some(&valid), true);
    let malformed_sandbox = lifecycle_retained_context(Some(&valid), Some(&invalid), false);
    let no_retained_context = lifecycle_retained_context(None, None, true);
    assert(workspace_without_image && !workspace_with_image && !sandbox_with_image && !malformed_sandbox && no_retained_context); // checks lifecycle_retained_context_rule with lifecycle_title_context_client::check_lifecycle_retained_context_rule in lifecycle_validation::retained_context_rejects_an_explicit_image_or_a_malformed_id
}

}
