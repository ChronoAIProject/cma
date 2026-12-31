use cma_sandbox_domain::agent_preference_record::valid_title;
use vstd::prelude::*;

verus! {

pub fn check_valid_title(title: &str) {
    let valid = valid_title(title);
    let ghost text = title@;
    let ghost has_control = exists |i: int| 0 <= i < text.len() && {
        let c = (#[trigger] text[i]) as u32;
        c < 32 || 127 <= c <= 159
    };
    let ghost trimmed = text.len() > 0 && !text[0].is_whitespace() && !text.last().is_whitespace();
    assert(valid == (trimmed && text.len() <= 64 && !has_control)); // checks valid_title_rule with agent_preference_record_client::check_valid_title in agent_preference_record_cases::agent_titles_follow_the_unicode_scalar_rule
}

}
