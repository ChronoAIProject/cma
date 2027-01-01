use cma_sandbox_domain::agent_creation_title::creation_title;
use vstd::prelude::*;

verus! {

pub fn check_creation_title(
    exact: &str, cleaned: Option<&str>, valid: bool, owner_named: bool, revision: u64,
) {
    let result = creation_title(exact, cleaned, valid, owner_named, revision);
    let ghost expected = match cleaned {
        Some(title) if valid && revision == 0 && title@.len() != 0 && exact@.len() != 0 => {
            if title@ == exact@ {
                Some((title, None))
            } else if owner_named {
                Some((title, Some(exact)))
            } else {
                None
            }
        },
        _ => None,
    };
    assert(result == expected); // checks creation_title_rule with agent_creation_title_client::check_creation_title in agent_creation_title_cases::only_user_names_changed_by_cleanup_get_an_initial_override
}

}
