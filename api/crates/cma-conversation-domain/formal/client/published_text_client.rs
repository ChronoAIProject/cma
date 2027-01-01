use cma_conversation_domain::published_text::published_text;
use vstd::prelude::*;

verus! {

pub fn check_published_text(content: &str) {
    let held = published_text(false, content);
    let released = published_text(true, content);
    assert(held is None && released is Some && released->0@ == content@); // checks published_text_rule with published_text_client::check_published_text in published_text::text_is_released_only_after_publication
}

}
